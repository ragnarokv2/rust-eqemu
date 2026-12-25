//! Tests: spells, buffs and disciplines.

use super::*;

#[test]
fn buff_fade_by_effect_takes_the_effect_and_an_optional_slot_to_skip() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:BuffFadeByEffect(22)
  e.other:BuffFadeByEffect(22, 3)
  e.other:BuffFadeByEffect(22, -1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let op = |skip| HostAction::MobOp {
        id: 3,
        op: MobOp::BuffFadeByEffect { effect: 22, skip },
    };
    assert_eq!(host.actions(), vec![op(None), op(Some(3)), op(None)]);
}

#[test]
fn hate_closest_client_and_spell_name_functions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.self:GetHateClosestClient()
  e.self:Say(c:GetName() .. " " .. eq.get_spell_name(5) .. " " .. tostring(eq.is_beneficial_spell(5)))
end"#,
    );
    for (id, x) in [(CLIENT, 50.0), (CLIENT + 1, 10.0)] {
        host.mobs.borrow_mut().insert(
            id,
            MobInfo {
                kind: Some(EntKind::Client),
                name: format!("Pc{id}"),
                pos: [x, 0.0, 0.0, 0.0],
                ..Default::default()
            },
        );
    }
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            hate_list: vec![CLIENT, CLIENT + 1],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains(&format!(
            "mob{} INVALID SPELL ID IN GETSPELLNAME false",
            CLIENT + 1
        )),
        "{:?}",
        host.calls()
    );
}

#[test]
fn spdat_predicates_go_to_the_host_and_default_for_a_missing_spell() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({tostring(eq.is_stun_spell(100)), tostring(eq.is_stun_spell(7)),
    tostring(eq.is_detrimental_spell(7)), eq.get_spell_level(100, 3), eq.get_spell_level(7, 3),
    eq.get_spell_effect_index(7, 1), tostring(eq.is_spell_usable_in_this_zone_type(100)),
    tostring(eq.is_spell_usable_in_this_zone_type(100, 4)),
    tostring(eq.is_effect_ignored_in_stacking(79)), tostring(eq.is_focus_limit(460)),
    tostring(eq.is_bard_only_stack_effect(1)), tostring(eq.get_spell(100).valid)}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("true,false,true,43,255,-1,true,false,true,true,false,false"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn memmed_spell_and_discipline_slot_lookups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(c:GetHealAmount() .. "/" .. c:GetSpellDamage())
  e.self:Say(table.concat({c:FindMemmedSpellBySlot(0), c:FindMemmedSpellBySlot(1), c:FindMemmedSpellBySlot(99),
    c:FindMemmedSpellBySpellID(202), c:FindMemmedSpellBySpellID(5), c:FindEmptyMemSlot(),
    c:GetDiscSlotBySpellID(5000), c:GetDiscSlotBySpellID(1), c:GetNextAvailableDisciplineSlot()}, ","))
end"#,
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("31/41")
            && host.calls().join("|").contains("200,0,0,2,-1,1,0,-1,1"),
        "{:?}",
        host.calls()
    );
}

/// `Lua_Mob::DeleteBucket` is void (upstream hands the script nothing) and `GetNextAvailableDisciplineSlot(start)`
/// looks from `start` on (spells.cpp:7194); both were found by the quest differential (DIFF_QUEST.md).
#[test]
fn delete_bucket_returns_nothing_and_the_discipline_slot_search_starts_where_asked() {
    let (q, host, _d) = setup(
        r##"function event_say(e)
  local c = e.other
  e.self:Say(select("#", c:DeleteBucket("k")) .. "/" .. c:GetNextAvailableDisciplineSlot() .. "," ..
    c:GetNextAvailableDisciplineSlot(0) .. "," .. c:GetNextAvailableDisciplineSlot(3) .. "," ..
    c:GetNextAvailableDisciplineSlot(99) .. "," .. c:GetNextAvailableDisciplineSlot(100))
end"##,
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the fake host has one discipline of spell 1 in slot 0, the other slots are empty
    let calls = host.calls().join("|");
    assert!(calls.contains("0/1,1,3,99,-1"), "{calls}");
}

#[test]
fn spell_book_gems_disciplines_and_lockouts_of_the_client() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:AddExpeditionLockout("E", "B", 60)
  local m = c:GetMemmedSpells()
  e.self:Say(c:MemmedCount() .. " " .. #m .. " " .. m[2] .. " " .. c:FindSpellBookSlotBySpellID(202) .. " "
    .. c:FindSpellBookSlotBySpellID(9) .. " " .. tostring(c:HasSpellScribed(201)) .. " "
    .. c:GetNextAvailableSpellBookSlot() .. " " .. c:GetNextAvailableSpellBookSlot(4) .. " "
    .. tostring(c:HasDisciplineLearned(5000)) .. tostring(c:HasDisciplineLearned(0)))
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
    assert!(
        host.calls()
            .join("|")
            .contains("2 2 202 3 -1 true 2 4 truefalse"),
        "{:?}",
        host.calls()
    );
    assert!(matches!(
        host.actions()[0],
        HostAction::MobOp {
            op: MobOp::AddDzLockout { seconds: 60, .. },
            ..
        }
    ));
}

#[test]
fn race_gender_and_spell_fade_calls_queue_ops_and_owner_id_reads_the_snapshot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:ChangeRace(126)
  e.self:ChangeGender(1)
  e.self:BuffFadeBySpellID(200)
  e.self:Say(e.self:GetOwnerID() .. " " .. e.self:GetBaseGender())
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            owner: 77,
            gender: 2,
            base_gender: 2,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("77 2"));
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
            MobOp::ChangeRace(126),
            MobOp::ChangeGender(1),
            MobOp::BuffFadeBySpell(200)
        ]
    );
}

#[test]
fn mob_signal_heading_buffs_camera_grid_pause_roambox_and_char_lookup() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Signal(5)
  e.other:Signal(6)
  e.self:SetGrid(12)
  e.self:PauseWandering(0)
  e.self:AI_SetRoambox(40, 10, -10, 20, -20)
  e.self:AI_SetRoambox(40, 10, -10, 20, -20, 3000, 500)
  e.self:BuffFadeAll()
  e.self:CameraEffect(500, 2.5)
  e.self:CameraEffect(100, 1, e.other)
  e.self:Say(tostring(e.other:FindBuff(100)) .. tostring(e.other:FindBuff(100, 8)) .. tostring(e.other:FindBuff(100, 9)) ..
    tostring(e.other:FindBuff(7)) .. "," .. e.self:CalculateHeadingToTarget(1, 2) .. "," ..
    eq.get_entity_list():GetClientByCharID(55):GetName())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            buffs: vec![(100, 8)],
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: 7, op };
    assert_eq!(
        host.actions(),
        vec![
            A::SignalNpc { npc: 7, signal: 5 },
            A::SignalClient {
                client: 3,
                signal: 6
            },
            op(MobOp::SetGrid(12)),
            op(MobOp::PauseWandering(0)),
            op(MobOp::SetRoambox {
                distance: 40.0,
                max_x: 10.0,
                min_x: -10.0,
                max_y: 20.0,
                min_y: -20.0,
                delay: 2500,
                min_delay: 1000
            }),
            op(MobOp::SetRoambox {
                distance: 40.0,
                max_x: 10.0,
                min_x: -10.0,
                max_y: 20.0,
                min_y: -20.0,
                delay: 3000,
                min_delay: 500
            }),
            op(MobOp::BuffFadeAll),
            A::CameraEffect {
                client: None,
                duration: 500,
                intensity: 2.5
            },
            A::CameraEffect {
                client: Some(3),
                duration: 100,
                intensity: 1.0
            },
        ]
    );
    let c = host.calls();
    assert!(c[0].contains("truetruefalsefalse,0,mob3"), "{c:?}");
}

#[test]
fn spell_finished_special_abilities_targetable_delete_item_spawn2_and_task_by_character() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:SpellFinished(2000, e.other)) .. tostring(e.self:SpellFinished(1, e.other)) .. tostring(e.self:SpellFinished(2000)))
  e.self:ProcessSpecialAbilities("1,1^6,1")
  e.self:SetTargetable(false)
  e.other:DeleteItemInInventory(23, 1, true)
  e.other:DeleteItemInInventory(24)
  eq.enable_spawn2(77)
  eq.disable_spawn2(78)
  eq.update_task_activity(55, 9, 2, 1)
  eq.update_task_activity(56, 9, 2, 1)
  e.self:Say(e.other:GetClassBitmask() .. "," .. e.self:GetClassBitmask())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            class: 12,
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let a = host.actions();
    assert_eq!(
        a[0],
        A::SpellFinished {
            caster: 7,
            target: 3,
            spell: 2000,
            resist_adjust: 0,
            is_proc: false,
            slot: 22,
            mana_used: 0
        }
    );
    assert_eq!(
        a[1],
        A::MobOp {
            id: 7,
            op: MobOp::ProcessSpecialAbilities("1,1^6,1".into())
        }
    );
    assert_eq!(
        a[2],
        A::MobOp {
            id: 7,
            op: MobOp::SetTargetable(false)
        }
    );
    assert_eq!(
        a[3],
        A::DeleteItem {
            client: 3,
            slot: 23,
            quantity: 1,
            update_client: true
        }
    );
    assert_eq!(
        a[4],
        A::DeleteItem {
            client: 3,
            slot: 24,
            quantity: 0,
            update_client: false
        }
    );
    assert_eq!(
        a[5],
        A::Spawn2Enabled {
            spawn2_id: 77,
            enabled: true
        }
    );
    assert_eq!(
        a[6],
        A::Spawn2Enabled {
            spawn2_id: 78,
            enabled: false
        }
    );
    assert_eq!(
        a[7],
        A::TaskActivity {
            client: 3,
            task_id: 9,
            activity_id: 2,
            count: 1
        }
    );
    assert_eq!(a.len(), 8, "{a:?}");
    let c = host.calls();
    assert!(c[0].contains("truefalsefalse"), "{c:?}");
    assert!(c[1].contains("2048,0"), "{c:?}");
}

#[test]
fn casting_appearance_npc_stats_and_send_sound() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SendSound()
  e.self:Say(tostring(e.self:IsCasting()) .. e.self:GetAppearance() .. "," .. e.self:GetNPCStat("AC") .. "," .. e.self:GetNPCStat("nope"))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            casting: true,
            appearance: 1,
            posture: 1,
            npc_stats: vec![("ac", 120.0)],
            ..Default::default()
        },
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.actions(), vec![HostAction::SendSound { client: 3 }]);
    assert!(
        host.calls()[0].contains("true1,120,0"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn special_ability_table_and_list_entries_iterate() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local n = 0
  for c in eq.get_entity_list():GetClientList().entries do n = n + 1 end
  e.self:Say(SpecialAbility.immune_melee .. "," .. n)
  e.self:SetRace(5)
  e.self:SetInvul(true)
  e.self:GotoBind()
  e.self:SetTimer("t", 2)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("19,1"), "{:?}", host.calls());
}

#[test]
fn client_worn_counts_train_disc_and_special_bind_location() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:TrainDisc(1234)
  local weight = c:CalcCurrentWeight()
  local z = eq.get_zone()
  e.self:Say(c:CountItemEquippedByID(1001) .. "," .. c:CountAugmentEquippedByID(77) .. "," .. tostring(c:HasAugmentEquippedByID(77)) ..
    tostring(c:HasAugmentEquippedByID(0)) .. "," .. tostring(z:IsSpecialBindLocation(1, 2, 3, 4)))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            slot_items: vec![
                (2, 1001, [77, 0, 0, 0, 0, 0]),
                (5, 1001, [77, 77, 0, 0, 0, 0]),
                (30, 1001, [77, 0, 0, 0, 0, 0]),
            ],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // slot 30 is not a worn slot
    assert!(
        host.calls().join("|").contains("say 7 2,3,truefalse,false"),
        "{:?}",
        host.calls()
    );
    assert!(host.actions().iter().any(|a| matches!(a, HostAction::MobOp { op: crate::MobOp::Set { key: "TrainDisc", args }, .. } if args[0] == 1234.0)));
}

#[test]
fn send_spell_effect_queues_the_effect() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SendSpellEffect(5, 6, 7, true, 8)
  e.self:SendSpellEffect(9, 1, 2, false, 3, true, e.other)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(
        matches!(
            a[0],
            HostAction::SendSpellEffect {
                id: 7,
                effect: 5,
                duration: 6,
                finish_delay: 7,
                zone_wide: true,
                unk020: 8,
                perm_effect: false,
                client: 0
            }
        ),
        "{a:?}"
    );
    assert!(
        matches!(
            a[1],
            HostAction::SendSpellEffect {
                effect: 9,
                perm_effect: true,
                client: CLIENT,
                ..
            }
        ),
        "{a:?}"
    );
}

#[test]
fn cast_spell_queues_the_cast_with_the_target_and_cast_time() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:CastSpell(2000, e.other:GetID())) .. tostring(e.self:CastSpell(2000, e.other:GetID(), 0, 500)) .. tostring(e.self:CastSpell(1, e.other:GetID())))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truetruefalse"),
        "{:?}",
        host.calls()
    );
    assert_eq!(
        host.actions(),
        vec![
            HostAction::CastSpell {
                caster: NPC,
                target: CLIENT,
                spell: 2000,
                cast_time: -1
            },
            HostAction::CastSpell {
                caster: NPC,
                target: CLIENT,
                spell: 2000,
                cast_time: 500
            },
        ]
    );
}

#[test]
fn invul_special_abilities_begin_cast_shop_target_and_spawn_lookups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetInvul(true)
  e.self:ClearSpecialAbilities()
  e.self:SendBeginCast(2000, 1500)
  e.self:MerchantCloseShop()
  e.self:MerchantOpenShop()
  e.self:SetTarget(e.other)
  local list = eq.get_entity_list()
  local found = list:GetNPCBySpawnID(77)
  local none = list:GetNPCBySpawnID(78)
  e.self:Say(tostring(e.self:GetInvul()) .. found:GetID() .. tostring(none.valid) .. tostring(list:GetSpawnByID(9):NPCPointerValid()) .. tostring(list:GetSpawnByID(78):NPCPointerValid()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            invul: true,
            spawn_group_id: 77,
            spawn_point_id: 77,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("true7falsetruefalse"),
        "{:?}",
        host.calls()
    );
    let a = host.actions();
    assert_eq!(
        a[0],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::SetInvul(true)
        }
    );
    assert_eq!(
        a[1],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::ProcessSpecialAbilities(String::new())
        }
    );
    assert_eq!(
        a[2],
        HostAction::BeginCast {
            id: NPC,
            spell: 2000,
            cast_time: 1500
        }
    );
    assert_eq!(
        a[3],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::MerchantOpen(false)
        }
    );
    assert_eq!(
        a[4],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::MerchantOpen(true)
        }
    );
    assert_eq!(
        a[5],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::SetTarget(CLIENT)
        }
    );
}

#[test]
fn spell_getters_read_through_the_host() {
    let (q, host, _d) = setup(
        r#"function event_cast_on(e)
  e.self:Say(e.spell:Name() .. " " .. e.spell:CastTime() .. " " .. e.spell:Base(2) .. " " .. e.spell:Base() .. " " .. e.spell:Mana())
end"#,
    );
    q.event_npc(
        Event::CastOn,
        NPC,
        Some(EntRef::client(CLIENT)),
        "2000 1 10 3",
        0,
        &[],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 Smite 3000 -2020 -2000 0 None"]);
}

#[test]
fn mob_reads_buff_count_behind_range_find_type_hate_top_item_stat() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o, me = e.other, e.self
  me:Say(o:BuffCount() .. o:BuffCount(true, false) .. o:BuffCount(false, true) .. o:BuffCount(false, false)
    .. " " .. tostring(o:BehindMob()) .. tostring(o:BehindMob(me)) .. tostring(me:BehindMob(o, 0, -10))
    .. tostring(me:BehindMob(o, 0, 10)) .. tostring(me:BehindMob(me))
    .. " " .. tostring(me:CombatRange(o)) .. tostring(o:CombatRange(me))
    .. " " .. tostring(o:FindType(7)) .. tostring(o:FindType(8)) .. tostring(o:FindType(7, true, 50))
    .. " " .. me:GetHateDamageTop(o):GetName()
    .. " " .. me:GetItemStat(100, "AC") .. me:GetItemStat(100, "magic") .. me:GetItemStat(100, "nonsense"))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            buffs: vec![(100, 8), (200, 8)],
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls()[0],
        "say 7 2110 truefalsetruefalsetrue truefalse truefalsetrue mob3 4010 None"
    );
}

#[test]
fn buff_fade_sweeps_and_buff_spell_ids() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o = e.other
  local ids = o:GetBuffSpellIDs()
  o:BuffFadeBeneficial()
  o:BuffFadeDetrimental()
  o:BuffFadeSongs()
  o:BuffFadeBySlot(3)
  o:BuffFadeBySlot(-1)
  o:BuffFadeDetrimentalByCaster(e.self)
  e.self:Say(#ids .. ids[1] .. ids[2])
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            buffs: vec![(100, 8), (200, 8)],
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use crate::{BuffFadeKind as K, HostAction as A, MobOp};
    let op = |k| A::MobOp {
        id: CLIENT,
        op: MobOp::BuffFade(k),
    };
    assert_eq!(
        host.actions(),
        vec![
            op(K::Beneficial),
            op(K::Detrimental),
            op(K::Songs),
            op(K::Slot(3)),
            op(K::DetrimentalByCaster(NPC)),
        ]
    );
    assert_eq!(host.calls()[0], "say 7 2100200 None");
}

/// The buff objects of a mob; `FindBuffBySlot` answers the slot's spell id (0 for none), as upstream's
/// uint16. Before, it answered a Buff object.
#[test]
fn buff_objects_read_the_slots_of_a_mob() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  local buffs = e.self:GetBuffs()
  out[#out + 1] = tostring(#buffs)
  out[#out + 1] = tostring(buffs[2]:GetSpellID())
  out[#out + 1] = tostring(e.self:FindBuffBySlot(1))
  out[#out + 1] = tostring(e.self:FindBuffBySlot(9)) .. tostring(e.self:FindBuffBySlot(-1))
  out[#out + 1] = buffs[1]:GetCasterName() .. "|" .. tostring(buffs[1]:IsPersistentBuff())
  out[#out + 1] = tostring(e.self:GetBuffSlotFromType(5))
  e.self:Say(table.concat(out, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("3,101,101,00,|false,-1")),
        "{:?}",
        host.calls()
    );
}

/// `Client:UseDiscipline(spell, target)`: the host's checks answer; a discipline it may use is cast (the
/// "UseDiscipline" set with spell and target), one it may not is not. On an NPC it is a nil method.
#[test]
fn use_discipline_asks_then_casts() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.other:UseDiscipline(900, 7)) .. tostring(e.other:UseDiscipline(901, 7)))
  e.self:UseDiscipline(900, 7)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(
        host.calls().iter().any(|c| c.contains("truefalse")),
        "{:?}",
        host.calls()
    );
    let casts: Vec<_> = host
        .actions()
        .into_iter()
        .filter(|a| {
            matches!(
                a,
                HostAction::MobOp {
                    op: crate::MobOp::Set {
                        key: "UseDiscipline",
                        ..
                    },
                    ..
                }
            )
        })
        .collect();
    assert_eq!(
        casts,
        vec![HostAction::MobOp {
            id: CLIENT,
            op: crate::MobOp::Set {
                key: "UseDiscipline",
                args: [900.0, 7.0, 0.0, 0.0]
            }
        }]
    );
    assert!(
        q.errors().iter().any(|e| e.contains("UseDiscipline")),
        "{:?}",
        q.errors()
    );
}

#[test]
fn hate_removal_apply_spell_and_instance_assignment() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:RemoveFromHateList(e.other)
  e.other:ApplySpell(200, 5)
  e.other:ApplySpellGroup(201)
  e.other:AssignToInstance(77)
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    assert!(acts.contains(&HostAction::RemoveFromHateList { npc: 7, target: 3 }));
    let buffs: Vec<&HostAction> = acts
        .iter()
        .filter(|a| {
            matches!(
                a,
                HostAction::Act {
                    op: crate::ActOp::ApplySpellBuff { .. },
                    ..
                }
            )
        })
        .collect();
    assert_eq!(buffs.len(), 2, "{acts:?}");
}

#[test]
fn apply_spell_and_set_spell_duration_over_solo_group_and_raid_lists() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:ApplySpellRaid(300, 5)
  c:SetSpellDurationRaid(301, 9)
  c:SetSpellDuration(302, 4)
  c:SetSpellDurationGroup(303, 4)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    for (id, name) in [(CLIENT, "Pc"), (CLIENT + 1, "Bob")] {
        host.mobs.borrow_mut().insert(
            id,
            MobInfo {
                kind: Some(EntKind::Client),
                name: name.into(),
                raid_id: 4,
                raid_members: vec![("Pc".into(), CLIENT, 1), ("Bob".into(), CLIENT + 1, 1)],
                ..Default::default()
            },
        );
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let count = |f: fn(&crate::ActOp) -> bool| {
        host.actions()
            .iter()
            .filter(|a| matches!(a, HostAction::Act { op, .. } if f(op)))
            .count()
    };
    assert_eq!(
        count(|o| matches!(
            o,
            crate::ActOp::ApplySpellBuff {
                spell: 300,
                duration: 5
            }
        )),
        2
    );
    assert_eq!(
        count(|o| matches!(
            o,
            crate::ActOp::SetBuffDuration {
                spell: 301,
                duration: 9,
                level: -1
            }
        )),
        2
    );
    // solo, and a group call without a group: the caster alone
    assert_eq!(
        count(|o| matches!(o, crate::ActOp::SetBuffDuration { spell: 302, .. })),
        1
    );
    assert_eq!(
        count(|o| matches!(o, crate::ActOp::SetBuffDuration { spell: 303, .. })),
        1
    );
}

#[test]
fn get_spell_stat_maps_the_cpp_identifiers_and_slots() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({eq.get_spell_stat(100, "Cast_Time"), eq.get_spell_stat(100, "base", 3),
    eq.get_spell_stat(100, "base"), eq.get_spell_stat(100, "base", 13), eq.get_spell_stat(100, "bogus"),
    eq.get_spell_stat(100, "damageshieldtype")}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("3000,-120,-100,0,0,0"), "{calls}");
}

/// eq.cast_spell(spell, target): the running NPC finishes the spell on the target mob; nothing for a mob that
/// is not there. Before, the function did not exist.
#[test]
fn cast_spell_has_the_owner_finish_the_spell_on_the_target() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.cast_spell(2000, e.other:GetID())
  eq.cast_spell(2000, 4321)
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
        vec![HostAction::SpellFinished {
            caster: NPC,
            target: CLIENT,
            spell: 2000,
            resist_adjust: 0,
            is_proc: false,
            slot: 22,
            mana_used: 0
        }]
    );
}

/// Client:ApplySpellRaid / SetSpellDuration(Group/Raid) reach the raid's clients (not its NPC member),
/// or the client alone without a group. Before, the methods were missing.
#[test]
fn apply_spell_raid_and_set_spell_duration() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:ApplySpellRaid(300)
  e.other:SetSpellDurationRaid(300, 10)
  e.other:SetSpellDurationGroup(301)
  e.other:SetSpellDuration(302, 5)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.raid_id = 9;
        c.raid_members = vec![("Tester".into(), 3, 0), ("Guard_Bob00".into(), 7, 0)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let on = |want: fn(&crate::ActOp) -> bool| {
        acts.iter()
            .filter_map(|a| match a {
                HostAction::Act { id, op } if want(op) => Some(*id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        on(|o| matches!(o, crate::ActOp::ApplySpellBuff { spell: 300, .. })),
        vec![3]
    );
    assert_eq!(
        on(|o| matches!(o, crate::ActOp::SetBuffDuration { .. })),
        vec![3, 3, 3],
        "{acts:?}"
    );
}

/// eq.get_quest_item() / eq.get_quest_spell(): the item of the running item event and the spell of the running
/// spell event; null in other events. Before, neither function existed.
#[test]
fn quest_item_and_spell_of_the_running_event() {
    let d = Dir::new();
    d.put(
        "global/items/4001.lua",
        "function event_item_click(e) e.owner:Message(9, 'item ' .. eq.get_quest_item():GetID() .. ' ' .. tostring(eq.get_quest_spell().valid)) end",
    );
    d.put(
        "global/spells/2000.lua",
        "function event_spell_effect(e) e.target:Message(9, 'spell ' .. eq.get_quest_spell():ID() .. ' ' .. tostring(eq.get_quest_item().valid)) return 0 end",
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    let c = Some(EntRef::client(CLIENT));
    let item = ItemInfo {
        id: 4001,
        ..Default::default()
    };
    q.event_item(Event::ItemClick, c, &item, "4001", "", 23, 0, None);
    q.event_spell(Event::SpellEffectClient, c, 2000, "9 12 45 3");
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("item 4001 false"), "{calls}");
    assert!(calls.contains("spell 2000 false"), "{calls}");
}
