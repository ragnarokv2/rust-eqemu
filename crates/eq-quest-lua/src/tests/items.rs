//! Tests: items, inventory, corpses and loot.

use super::*;

#[test]
fn item_scripts_run_for_a_click_by_script_file_id_or_item_id() {
    let d = Dir::new();
    d.put(
        "global/items/4001.lua",
        "function event_item_click_cast(e) e.owner:Message(9, 'cast ' .. e.self:GetID() .. ' ' .. e.slot_id) return 1 end",
    );
    d.put(
        "global/items/script_30066.lua",
        "function event_item_click(e) e.owner:Message(9, 'script ' .. e.self:GetID()) end",
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    let it = |id| ItemInfo {
        id,
        ..Default::default()
    };
    assert!(q.item_has_sub(4001, "4001", Event::ItemClickCast));
    assert!(!q.item_has_sub(4001, "4001", Event::ItemClick));
    assert!(q.item_has_sub(1, "script_30066", Event::ItemClick));
    assert!(!q.item_has_sub(2, "2", Event::ItemClick));
    let c = Some(EntRef::client(CLIENT));
    assert_eq!(
        q.event_item(Event::ItemClickCast, c, &it(4001), "4001", "", 23, 0, None)
            .0,
        1
    );
    assert_eq!(
        q.event_item(Event::ItemClick, c, &it(1), "script_30066", "", 5, 0, None)
            .0,
        0
    );
    assert_eq!(
        host.calls(),
        vec![
            format!("message {CLIENT} 9 cast 4001 23"),
            format!("message {CLIENT} 9 script 1")
        ]
    );
}

#[test]
fn learn_recipe_self_cast_and_character_faction() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:LearnRecipe(5)
  e.other:LearnRecipe(6)
  eq.self_cast(2000)
  e.self:Say(e.other:GetCharacterFactionLevel(404) .. " " .. e.other:GetCharacterFactionLevel(1) .. " " .. e.other:GetModCharacterFactionLevel(4))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 9,
            char_factions: vec![(404, -75)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("-75 0 8"), "{calls}");
    assert_eq!(host.actions().len(), 1, "{:?}", host.actions());
    assert!(
        calls.contains("You have learned the recipe Tea!"),
        "{calls}"
    );
    assert_eq!(calls.matches("learned the recipe").count(), 1, "{calls}");
}

#[test]
fn merchant_shop_wandering_and_navigation_calls_queue_actions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.merchant_set_item(8014, 13014, 20)
  eq.merchant_set_item(8014, 13015)
  e.self:MerchantCloseShop()
  e.self:MerchantOpenShop()
  e.self:ResumeWandering()
  e.self:NavigateTo(-782, -1319, -43)
  e.self:RunTo(1, 2, 3)
  e.self:WalkTo(1, 2, 3)
  e.self:Say(e.other:GetClientVersion())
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
    assert!(host.calls().join("|").contains('7'));
    let acts = host.actions();
    assert_eq!(acts.len(), 8, "{acts:?}");
    assert_eq!(
        acts[0],
        HostAction::MerchantSetItem {
            npc_type_id: 8014,
            item_id: 13014,
            quantity: 20
        }
    );
    assert!(matches!(
        acts[1],
        HostAction::MerchantSetItem { quantity: 0, .. }
    ));
    assert!(matches!(
        acts[2],
        HostAction::MobOp {
            op: MobOp::MerchantOpen(false),
            ..
        }
    ));
    assert!(matches!(
        acts[3],
        HostAction::MobOp {
            op: MobOp::MerchantOpen(true),
            ..
        }
    ));
    assert!(matches!(
        acts[4],
        HostAction::MobOp {
            op: MobOp::ResumeWandering,
            ..
        }
    ));
    assert!(matches!(
        acts[5],
        HostAction::MobOp {
            op: MobOp::NavigateTo { run: None, .. },
            ..
        }
    ));
    assert!(matches!(
        acts[6],
        HostAction::MobOp {
            op: MobOp::NavigateTo {
                run: Some(true),
                ..
            },
            ..
        }
    ));
    assert!(matches!(
        acts[7],
        HostAction::MobOp {
            op: MobOp::NavigateTo {
                run: Some(false),
                ..
            },
            ..
        }
    ));
}

#[test]
fn client_save_nuke_item_alt_currency_and_class_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:Save(1)
  c:NukeItem(19720)
  c:NukeItem(5, 2)
  c:AddAlternateCurrencyValue(4, 10)
  c:SetAlternateCurrencyValue(4, 3)
  c:SetBaseRace(1)
  c:SetDeity(396)
  e.self:Say(tostring(c:RemoveAlternateCurrencyValue(4, 1)) .. " " .. c:GetAlternateCurrencyValue(4)
    .. " " .. tostring(c:HasClassID(3)) .. tostring(c:HasClassID(4)))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            class: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // no saved balance (the fake host answers nothing): a removal is refused
    assert!(host.calls().join("|").contains("false 0 truefalse"));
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
            MobOp::ClientSave,
            MobOp::NukeItem {
                item_id: 19720,
                wh: 0xFF
            },
            MobOp::NukeItem { item_id: 5, wh: 2 },
            MobOp::AltCurrencyAdd {
                currency: 4,
                amount: 10
            },
            MobOp::AltCurrencySet {
                currency: 4,
                value: 3
            },
            MobOp::SetBaseRace(1),
            MobOp::SetDeity(396),
        ]
    );
}

#[test]
fn key_ring_list_get_remove_clear() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:KeyRingList()
  e.self:Say(table.concat(c:GetKeyRing(), ",") .. tostring(c:KeyRingRemove(7)) .. tostring(c:KeyRingClear()))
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
    let c = host.calls();
    assert!(
        c.contains(&format!("message {CLIENT} 4 Keys on Keyring:")),
        "{c:?}"
    );
    assert!(c.contains(&format!("message {CLIENT} 4 Item11")), "{c:?}");
    assert!(c.iter().any(|l| l.contains("7,11truetrue")), "{c:?}");
}

#[test]
fn client_items_skills_flags_aa_points_and_key_ring() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetZoneFlag(5)
  c:ClearZoneFlag(6)
  c:AddAAPoints(3)
  c:AddItem({item_id = 1001, charges = 2, augment_two = 77, attuned = true})
  c:AddItem({item_id = 1002, charges = 1, slot_id = 23})
  e.self:Say(tostring(c:HasItemEquippedByID(1001)) .. tostring(c:HasItemEquippedByID(5)) .. "," ..
    c:GetItemIDAt(2) .. "," .. c:GetItemIDAt(3) .. "," .. c:GetAugmentIDAt(2, 1) .. "," ..
    table.concat(c:GetAugmentIDsBySlotID(2), ":") .. "," .. #c:GetAugmentIDsBySlotID(3) .. "," ..
    c:GetSkill(8) .. "," .. c:GetRawSkill(8) .. "," .. c:GetLanguageSkill(1) .. "," .. c:GetDeity() .. "," ..
    tostring(c:HasZoneFlag(5)) .. tostring(c:HasZoneFlag(9)) .. tostring(c:IsGrouped()) .. "," .. c:GetClientVersionBit() ..
    tostring(c:KeyRingCheck(11)) .. tostring(c:KeyRingAdd(12)))
end"#,
    );
    let mut skills = vec![0u32; 100];
    skills[8] = 150;
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            slot_items: vec![(2, 1001, [0, 77, 0, 0, 0, 0])],
            equipped: vec![1001],
            skills,
            languages: vec![0, 99],
            zone_flags: vec![5],
            deity: 207,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(
        c[0].contains("truefalse,1001,-1,77,0:77:0:0:0:0,0,150,150,99,207,truefalsefalse,64"),
        "{c:?}"
    );
    use HostAction as A;
    let a = host.actions();
    assert_eq!(
        a[0],
        A::ZoneFlag {
            client: 3,
            zone: 5,
            set: true
        }
    );
    assert_eq!(
        a[1],
        A::ZoneFlag {
            client: 3,
            zone: 6,
            set: false
        }
    );
    assert_eq!(
        a[2],
        A::AddAaPoints {
            client: 3,
            points: 3
        }
    );
    assert_eq!(
        a[3],
        A::AddItem {
            client: 3,
            item_id: 1001,
            charges: 2,
            augments: [0, 77, 0, 0, 0, 0],
            attuned: true,
            slot: 33
        }
    );
    assert!(matches!(
        &a[4],
        A::AddItem {
            slot: 23,
            item_id: 1002,
            ..
        }
    ));
    let d = host.data_log.borrow();
    assert!(
        d.iter()
            .any(|l| l.contains("KeyRingCheck") && l.contains("item_id: 11"))
    );
    assert!(
        d.iter()
            .any(|l| l.contains("KeyRingAdd") && l.contains("item_id: 12"))
    );
}

#[test]
fn npc_add_item_set_heading_fly_mode() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:AddItem(1001, 3, true)
  e.self:SetHeading(128)
  e.self:SetFlyMode(1)
  e.self:Say(tostring(e.self:IsResumedFromZoneSuspend()) .. #eq.get_characters_in_instance(5))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert_eq!(a.len(), 3, "{a:?}");
    assert!(matches!(
        a[0],
        HostAction::NpcAddItem {
            item_id: 1001,
            charges: 3,
            equip: true,
            ..
        }
    ));
    assert!(host.calls()[0].contains("false0"), "{:?}", host.calls());
}

#[test]
fn add_item_charges_do_not_wrap() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:AddItem({item_id = 5, charges = 65536})
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(matches!(
        host.actions()[0],
        HostAction::AddItem {
            charges: i16::MAX,
            ..
        }
    ));
}

/// The NPC loot calls of the quests in the server's quests dir (`e.self:AddItem(id, charges)`,
/// `npc:AddItem(id, 0, true)`, `spawns[i]:CastToNPC():AddItem(...)`) and the rest of the NPC loot methods.
#[test]
fn npc_loot_methods_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:AddItem(60200, 1)
  e.self:AddItem(30149, 0, true)
  e.self:AddItem(5, 3, false, 11, 12)
  e.other:CastToClient()
  e.self:CastToNPC():AddItem(54083, 1)
  e.self:AddItem(0, 1)
  e.self:AddItem("x", -4)
  e.self:AddLootTable()
  e.self:AddLootTable(77)
  e.self:RemoveItem(60200)
  e.self:RemoveItem(5, 2, 9)
  e.self:ClearLootItems()
  e.self:AddLootCash(1, 2, 3, 4)
  e.self:RemoveLootCash()
  e.self:Say(e.self:CountLoot() .. "," .. e.self:GetLoottableID() .. "," ..
    e.self:GetLootItemIDBySlot(4) .. "," .. e.self:GetFirstLootSlotByItemID(5) .. "," ..
    e.self:GetFirstLootSlotByItemID(404) .. "," .. table.concat(e.self:GetLootList().entries, "+") .. "," ..
    tostring(e.self:HasItem(5)) .. "," ..
    tostring(e.self:HasItem(404)) .. "," .. e.self:CountItem(60200) .. "," .. e.self:CountItem(5))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "an_npc".into(),
            loot: vec![(60200, 3), (5, 4), (60200, 5)],
            loot_charges: vec![0, 1, 20],
            loottable_id: 321,
            ..Default::default()
        },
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
        host.calls()[0].contains("3,321,5,4,0,60200+5,true,false,21,1"),
        "{:?}",
        host.calls()
    );
    use HostAction as A;
    let a = host.actions();
    let n = NPC;
    assert_eq!(
        a[0],
        A::NpcAddItem {
            npc: n,
            item_id: 60200,
            charges: 1,
            equip: true,
            augments: [0; 6]
        }
    );
    assert_eq!(
        a[1],
        A::NpcAddItem {
            npc: n,
            item_id: 30149,
            charges: 0,
            equip: true,
            augments: [0; 6]
        }
    );
    assert_eq!(
        a[2],
        A::NpcAddItem {
            npc: n,
            item_id: 5,
            charges: 3,
            equip: false,
            augments: [11, 12, 0, 0, 0, 0]
        }
    );
    assert_eq!(
        a[3],
        A::NpcAddItem {
            npc: n,
            item_id: 54083,
            charges: 1,
            equip: true,
            augments: [0; 6]
        }
    );
    // an item id of 0 or a text is nothing to add
    assert_eq!(
        a[4],
        A::NpcAddLootTable {
            npc: n,
            table: None
        }
    );
    assert_eq!(
        a[5],
        A::NpcAddLootTable {
            npc: n,
            table: Some(77)
        }
    );
    assert_eq!(
        a[6],
        A::NpcRemoveItem {
            npc: n,
            item_id: 60200,
            quantity: 0,
            slot: 0
        }
    );
    assert_eq!(
        a[7],
        A::NpcRemoveItem {
            npc: n,
            item_id: 5,
            quantity: 2,
            slot: 9
        }
    );
    assert_eq!(a[8], A::NpcClearLoot { npc: n });
    assert_eq!(
        a[9],
        A::NpcLootCash {
            npc: n,
            copper: 1,
            silver: 2,
            gold: 3,
            platinum: 4
        }
    );
    assert_eq!(
        a[10],
        A::NpcLootCash {
            npc: n,
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 0
        }
    );
    assert_eq!(a.len(), 11);
}

// ---- spell scripts (QuestParserCollection::SpellHasQuestSub / EventSpell, handle_spell_event) -------

#[test]
fn item_scripts_discovery_scale_calc_and_fields() {
    let d = Dir::new();
    // the zone's items dir wins over global; the script name is the charm file or the id
    d.put(
        "testzone/items/CHRMTest.lua",
        r#"function event_scale_calc(e)
  e.self:SetScale(0.5)
  e.owner:Message(1, "calc " .. e.self:GetID() .. " " .. e.self:GetExp())
end
function event_equip_item(e) e.owner:Message(2, "equip " .. e.slot_id) return 4 end"#,
    );
    d.put(
        "global/items/CHRMTest.lua",
        "function event_scale_calc(e) e.owner:Message(9, 'global') end",
    );
    d.put(
        "global/items/default.lua",
        "function event_item_enter_zone(e) e.self:AddExp(7) e.owner:Message(3, 'enter ' .. e.self:GetExp()) end",
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    let item = ItemInfo {
        id: 1234,
        name: "Charm".into(),
        ..Default::default()
    };
    assert_eq!(Event::ScaleCalc.id(), 35);
    assert_eq!(Event::ItemEnterZone.id(), 36);
    assert!(q.item_has_sub(1234, "CHRMTest", Event::ScaleCalc));
    assert!(!q.item_has_sub(1234, "CHRMTest", Event::ItemClick));
    // a second instance of the item id uses the status cached for the id
    let (ret, exp) = q.event_item(
        Event::ScaleCalc,
        Some(EntRef::client(CLIENT)),
        &item,
        "CHRMTest",
        "",
        0,
        100,
        None,
    );
    assert_eq!((ret, exp), (0, 5000));
    assert_eq!(host.calls(), vec!["message 3 1 calc 1234 5000"]);
    host.calls.borrow_mut().clear();
    let (ret, _) = q.event_item(
        Event::EquipItem,
        Some(EntRef::client(CLIENT)),
        &item,
        "CHRMTest",
        "",
        13,
        100,
        None,
    );
    assert_eq!(ret, 4);
    assert_eq!(host.calls(), vec!["message 3 2 equip 13"]);
    host.calls.borrow_mut().clear();
    // another item with no script of its own name: default.lua
    assert!(q.item_has_sub(99, "99", Event::ItemEnterZone));
    let other = ItemInfo {
        id: 99,
        ..Default::default()
    };
    let (_, exp) = q.event_item(
        Event::ItemEnterZone,
        Some(EntRef::client(CLIENT)),
        &other,
        "99",
        "",
        0,
        5,
        None,
    );
    assert_eq!(exp, 12);
    assert_eq!(host.calls(), vec!["message 3 3 enter 12"]);
}

#[test]
fn inventory_augments_faction_and_corpse_items_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local inv = e.other:GetInventory()
  local it = inv:GetItem(13)
  local none = inv:GetItem(14)
  local bagged = inv:GetItem(23, 2)
  e.self:Say(it:GetID() .. " " .. tostring(none.valid) .. " " .. tostring(bagged.valid)
    .. " " .. tostring(it:GetAugment(0).valid) .. " " .. it:GetAugment(1):GetID()
    .. " " .. tostring(none:GetAugment(1).valid)
    .. " " .. e.other:GetFactionLevel(555, 0, 1, 2, 3, 77, e.self)
    .. " " .. e.other:GetFactionLevel(555, 0, 1, 2, 3, 77, nil)
    .. " " .. tostring(e.other:HasItemOnCorpse(300)) .. " " .. tostring(e.other:HasItemOnCorpse(301))
    .. " " .. inv:GetSlotByItemInst(it) .. ":" .. inv:GetSlotByItemInst(none) .. ":" .. inv:GetSlotByItemInst(nil))
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls();
    assert!(
        calls.contains(&"item_at 3 23 Some(2)".to_string()),
        "{calls:?}"
    );
    assert!(
        calls.contains(
            &"faction 3 FactionArgs { char_id: 555, race: 1, class: 2, deity: 3, faction: 77, npc: Some(7) }"
                .to_string()
        ),
        "{calls:?}"
    );
    assert!(
        calls.iter().any(|c| c.ends_with("npc: None }")),
        "{calls:?}"
    );
    assert_eq!(
        calls.last().unwrap(),
        "say 7 100 false false false 300 false 3 3 true false 13:-1:-1 None"
    );
    let d = host.data_log.borrow();
    assert!(
        d.iter()
            .any(|l| l == "ItemOnCorpse { char_id: 555, item_id: 300 }"),
        "{d:?}"
    );
}

#[test]
fn inventory_and_faction_calls_are_client_only() {
    let (q, _host, _d) = setup(
        r#"function event_say(e)
  e.self:GetFactionLevel(1, 0, 1, 1, 1, 1, nil)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(
        q.errors().iter().any(|e| e.contains("GetFactionLevel")),
        "{:?}",
        q.errors()
    );
}

#[test]
fn a_corpse_answers_its_npc_type_id() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = eq.get_entity_list():GetCorpseByID(9)
  e.self:Say("type " .. c:GetNPCTypeID())
end"#,
    );
    host.add_mob(9, EntKind::Corpse, "a_rat`s_corpse", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("type 555"), "{:?}", host.calls());
}

#[test]
fn min_max_dmg_pseudo_root_and_item_scale() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetPseudoRoot(true)
  e.self:Say(e.self:GetMinDMG() .. "-" .. e.self:GetMaxDMG())
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            npc_stats: vec![("min_hit", 5.0), ("max_hit", 40.0)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("5-40"), "{:?}", host.calls());
}

#[test]
fn get_owner_default_race_size_and_count_item() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  eq.get_owner():Say("owner " .. e.self:GetDefaultRaceSize(1, 0) .. " " .. e.other:CountItem(5) .. " " .. e.other:GetGMStatus())
end"#,
    );
    let host = Rc::new(Fake::default());
    host.add_mob(7, EntKind::Npc, "Guard_Bob00", [0.0; 4]);
    host.add_mob(3, EntKind::Client, "Tester", [0.0; 4]);
    let q = QuestEngine::new(
        host.clone(),
        QuestPaths {
            quest_dirs: vec![d.0.clone()],
            lua_module_dirs: vec![],
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 owner 6 0 0 None"]);
}

#[test]
fn popup_goes_to_the_initiator_and_clear_item_list_clears_loot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.popup("T", "body")
  eq.popup("T2", "b2", 7, 1, 30)
  e.self:ClearItemList()
  e.other:ClearItemList()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::PopupToClient {
                client: CLIENT,
                title: "T".into(),
                text: "body".into(),
                popup_id: 0,
                buttons: 0,
                duration: 0
            },
            HostAction::PopupToClient {
                client: CLIENT,
                title: "T2".into(),
                text: "b2".into(),
                popup_id: 7,
                buttons: 1,
                duration: 30
            },
            HostAction::NpcClearLoot { npc: NPC },
        ]
    );
    // no initiator: nothing is sent
    let (q, host, _d) = setup(r#"function event_spawn(e) eq.popup("T", "x") end"#);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().is_empty());
}

#[test]
fn buried_corpses_count_bury_and_summon() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_player_corpse_count(9) .. " " .. eq.get_player_buried_corpse_count(9) .. " "
    .. eq.get_player_buried_corpse_count(0) .. " " .. tostring(eq.bury_player_corpse(4)) .. " "
    .. tostring(eq.bury_player_corpse(5)) .. " " .. tostring(eq.bury_player_corpse(0)) .. " "
    .. select('#', eq.summon_buried_player_corpse(9, 1, 2, 3, 4)))
  eq.summon_buried_player_corpse(0, 1, 2, 3, 4)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(
        c.contains(&"say 7 3 2 0 true false false 0 None".to_string()),
        "{c:?}"
    );
    assert_eq!(
        host.actions(),
        vec![
            HostAction::DepopBuriedCorpse {
                char_id: 4,
                corpse_id: 55
            },
            HostAction::SummonBuriedCorpse {
                char_id: 9,
                pos: [1.0, 2.0, 3.0, 4.0]
            },
        ]
    );
}

#[test]
fn corpse_lookups_and_mob_list() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  local n = 0
  for c in l:GetCorpseList().entries do n = n + 1 end
  local m = 0
  for x in l:GetMobList().entries do m = m + 1 end
  e.self:Say(n .. " " .. m .. " " .. tostring(l:GetCorpseByID(20):IsPlayerCorpse()) .. " "
    .. tostring(l:GetCorpseByID(21):IsNPCCorpse()) .. " " .. tostring(l:GetCorpseByID(21):IsPlayerCorpse())
    .. " " .. tostring(l:GetCorpseByID(7).null) .. " " .. tostring(e.self:IsPlayerCorpse()))
end"#,
    );
    host.add_mob(20, EntKind::Corpse, "Bob's corpse", [0.0; 4]);
    host.add_mob(21, EntKind::Corpse, "a rat's corpse", [0.0; 4]);
    host.mobs.borrow_mut().get_mut(&20).unwrap().player_corpse = true;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let mobs = host.entities(EntKind::Npc).len() + host.entities(EntKind::Client).len();
    assert_eq!(
        host.calls().last().unwrap(),
        &format!("say 7 2 {mobs} true true false true false None")
    );
}

#[test]
fn bind_skill_class_and_corpse_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetBindPoint() c:SetBindPoint(13) c:SetBindPoint(13, 5, 10, 20, 30)
  c:SetSkillPoints(9) c:IncreaseSkill(5) c:IncreaseSkill(5, 3) c:SetBaseClass(4)
  e.self:Say(c:GetCorpseCount() .. "," .. c:GetCorpseID(1))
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
    let keys: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as i64, args[1] as i64, args[3] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("SetBindPoint", 0, 0, 0),
            ("SetBindPoint", 14 << 16, 0, 0),
            ("SetBindPoint", 14 << 16 | 5, 10, 30),
            ("SetSkillPoints", 9, 0, 0),
            ("IncreaseSkill", 5, 1, 0),
            ("IncreaseSkill", 5, 3, 0),
            ("SetBaseClass", 4, 0, 0),
        ]
    );
}

#[test]
fn inventory_read_calls_of_a_null_and_a_real_inventory() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local inv = e.other:GetInventory()
  e.self:Say(table.concat({tostring(inv:CheckNoDrop(23)), tostring(inv:SupportsContainers(23)), inv:FindFreeSlot(false, true),
    inv:FindFreeSlot(true, false, 3, true), inv:HasItemByUse(5), inv:HasItemByUse(5, 2, 1),
    tostring(inv:HasSpaceForItem(e.self, 1))}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("say 7 false,false,0,0,0,0,false"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn get_class_name_item_link_and_find_ground_z_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_class_name(1, 70) .. "|" .. eq.item_link(5) .. "|" .. e.self:FindGroundZ(1, 2))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the Fake host has no zone: the class name is empty, the item unknown, the z invalid
    assert_eq!(
        host.calls(),
        vec!["say 7 |INVALID ITEM ID IN VARLINK|-999999 None"]
    );
}

#[test]
fn zone_marquee_depop_zone_and_item_name() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.zone_marquee(MT.Yellow, "hi")
  eq.depop_zone(true)
  eq.repop_zone()
  e.self:Say(eq.get_item_name(7))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("item7"), "{:?}", host.calls());
    let a = host.actions();
    assert!(matches!(
        a[0],
        HostAction::Marquee {
            client: CLIENT,
            priority: 510,
            duration: 3000,
            ..
        }
    ));
    assert_eq!(a[1], HostAction::DepopZone { start_timer: true });
    assert_eq!(a[2], HostAction::RepopZone { forced: false });
}

#[test]
fn item_getters_read_through_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local it = e.other:GetInventory():GetItem(13):GetItem()
  e.self:Say(it:ID() .. " " .. it:Name() .. " " .. it:AC() .. " " .. tostring(it:Magic()) .. " " .. it:Weight()
    .. " [" .. it:Lore() .. "] " .. it:HP() .. " " .. tostring(it:valid()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls();
    assert_eq!(calls[1], "say 7 100 Item100 40 true 1.5 [] 0 true None");
}

#[test]
fn enable_title_set_item_inst_get_item_slot_and_admin() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local it = e.other:GetInventory():GetItem(13)
  e.other:EnableTitleSet(4)
  e.self:Say(it:GetItem(1):GetID() .. " " .. tostring(it:GetItem(0).valid) .. " " .. tostring(it:GetItem(9).valid)
    .. " " .. it:GetItem():ID() .. " " .. e.other:Admin())
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.data_log
            .borrow()
            .contains(&"TitleEnable { char_id: 555, title_set: 4 }".to_string())
    );
    // socket 1 holds item 300, socket 0 is empty (a null instance), the item itself is 100
    assert!(
        host.calls()
            .contains(&"say 7 300 false false 100 0 None".to_string()),
        "{:?}",
        host.calls()
    );
}

/// NPC:HasItem / CountItem read the NPC's loot (a stack counts its charges). Before, they reached
/// the Client methods and failed on an NPC.
#[test]
fn npc_has_and_count_item() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:HasItem(5)) .. tostring(e.self:HasItem(7)) .. " " .. e.self:CountItem(5))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            loot: vec![(5, 1), (6, 2), (5, 3)],
            loot_charges: vec![4, 1, 0],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truefalse 5"),
        "{:?}",
        host.calls()
    );
}

/// Corpse:HasItem / CountItem read the loot (no charges known: each item counts 1) and AddItem changes
/// it. Before, the calls reached the Client methods and failed on a corpse.
#[test]
fn corpse_has_count_and_add_item() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(tostring(c:HasItem(5)) .. tostring(c:HasItem(7)) .. " " .. c:CountItem(5) .. " " .. c:CountItem(7))
  c:AddItem(1001, 2, 22)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Corpse),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::corpse(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truefalse 2 0"),
        "{:?}",
        host.calls()
    );
    assert!(host.actions().contains(&HostAction::CorpseOp {
        id: CLIENT,
        op: crate::CorpseOp::AddItem {
            item_id: 1001,
            charges: 2,
            slot: 22,
            augs: [0; 5],
        },
    }));
}

#[test]
fn corpse_getters_and_changes() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local list = {}
  for id in c:GetLootList().entries do table.insert(list, id) end
  e.self:Say(c:GetCharID() .. " " .. c:GetDBID() .. " " .. c:GetOwnerName() .. " " .. c:GetDecayTime() .. " " ..
    tostring(c:IsRezzed()) .. tostring(c:IsEmpty()) .. " " .. c:CountItems() .. " " .. c:GetWornItem(13) .. " " ..
    c:GetItemIDBySlot(2) .. " " .. c:GetFirstSlotByItemID(5) .. " " .. tostring(c:CanMobLoot(9)) .. tostring(c:CanMobLoot(8))
    .. " " .. table.concat(list, ","))
  e.self:Say("locked " .. tostring(c:IsLocked()))
  c:Lock()
  c:UnLock()
  c:SetDecayTimer(500)
  c:ResetDecayTimer()
  c:SetCash(1, 2, 3, 4)
  c:RemoveCash()
  c:RemoveItemByID(5)
  c:RemoveItemByID(5, 2)
  c:ResetLooter()
  local pc = eq.get_entity_list():GetClientByID(4)
  c:AddLooter(pc)
  c:AllowMobLoot(pc, 4)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Corpse),
            ..Default::default()
        },
    );
    host.mobs.borrow_mut().insert(
        4,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 9,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::corpse(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls()[0],
        "say 7 55 66 Bob 1500 falsefalse 3 6 6 1 truefalse 5,6,5 None"
    );
    use crate::{CorpseOp as C, HostAction as A};
    let op = |op| A::CorpseOp { id: CLIENT, op };
    assert_eq!(
        host.actions(),
        vec![
            op(C::Lock(true)),
            op(C::Lock(false)),
            op(C::SetDecayTimer(500)),
            op(C::ResetDecayTimer),
            op(C::SetCash {
                copper: 1,
                silver: 2,
                gold: 3,
                platinum: 4
            }),
            op(C::RemoveCash),
            op(C::RemoveItemById {
                item_id: 5,
                quantity: 0
            }),
            op(C::RemoveItemById {
                item_id: 5,
                quantity: 2
            }),
            op(C::ResetLooter),
            op(C::AddLooter(9)),
            op(C::AllowLooter {
                slot: 4,
                char_id: 9
            }),
        ]
    );
}

#[test]
fn inventory_slot_arithmetic_and_worn_item_reads() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local inv = e.other:GetInventory()
  local aug = inv:GetAugmentIDsBySlotID(2)
  e.self:Say(inv:CalcSlotId(23) .. " " .. inv:CalcSlotId(23, 3) .. " " .. inv:CalcBagIdx(4000) .. " " ..
    inv:CalcSlotFromMaterial(1) .. " " .. inv:CalcMaterialFromSlot(17) .. " " ..
    inv:CountItemEquippedByID(900) .. tostring(inv:HasItemEquippedByID(900)) .. tostring(inv:HasItemEquippedByID(5)) .. " " ..
    inv:CountAugmentEquippedByID(77) .. tostring(inv:HasAugmentEquippedByID(77)) .. tostring(inv:HasAugmentEquippedByID(0)) ..
    " " .. #aug .. aug[1] .. aug[2])
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            slot_items: vec![
                (2, 900, [77, 0, 0, 0, 0, 0]),
                (5, 900, [77, 77, 0, 0, 0, 0]),
                // not worn: a bag slot
                (23, 900, [77, 0, 0, 0, 0, 0]),
            ],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the Fake host answers the slot arithmetic with a + b + kind
    assert_eq!(
        host.calls()[0],
        "say 7 23 27 4002 4 21 2truefalse 3truefalse 6770 None"
    );
}

#[test]
fn item_instance_item_id_type_price_and_augments() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local it = e.other:GetInventory():GetItem(13)
  local ids = it:GetAugmentIDs()
  e.self:Say(it:GetItemID() .. " " .. it:GetItemType() .. " " .. it:GetPrice() .. " " .. it:GetAugmentType() .. " " ..
    tostring(it:IsAugmented()) .. tostring(it:ContainsAugmentByID(300)) .. tostring(it:ContainsAugmentByID(0)) .. " " ..
    it:CountAugmentByID(300) .. " " .. it:GetAugmentItemID(1) .. " " .. #ids .. ids[2])
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the Fake item answers AC 40 and no other column
    assert_eq!(
        host.calls().last().unwrap(),
        "say 7 100 0 0 0 truetruefalse 1 300 6300 None"
    );
}

#[test]
fn item_inst_reads_the_instance_data_and_the_item_columns() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  local i = e.trade.item1
  local out = {}
  out[#out + 1] = tostring(i:GetColor()) .. tostring(i:IsAttuned()) .. tostring(i:IsInstNoDrop())
  out[#out + 1] = i:GetCustomData("a") .. "|" .. i:GetCustomDataString()
  out[#out + 1] = tostring(i:GetEvolveAmount()) .. "/" .. tostring(i:GetEvolveProgression()) .. "/" .. tostring(i:GetAugmentEvolveUniqueID(1))
  out[#out + 1] = tostring(i:GetTotalItemCount()) .. tostring(i:GetSerialNumber()) .. tostring(i:GetTaskDeliveredCount())
  out[#out + 1] = tostring(i:IsWeapon()) .. tostring(i:IsAmmo()) .. tostring(i:IsExpendable()) .. tostring(i:IsAugmentable()) .. tostring(i:IsType(0))
  out[#out + 1] = tostring(i:IsEquipable(1, 1)) .. tostring(i:IsEquipable(13)) .. tostring(i:IsEquipable(14)) .. tostring(i:IsEvolving()) .. tostring(i:GetItemScriptID()) .. tostring(i:GetMaxEvolveLvl())
  out[#out + 1] = tostring(i:Clone():GetID()) .. tostring(i:GetUnscaledItem():null())
  e.self:Say(table.concat(out, ","))
end"#,
    );
    let ext = ItemExt {
        color: 7,
        attuned: true,
        serial_number: 12,
        custom_data: vec![("a".into(), "1".into()), ("b".into(), "2".into())],
        evolve_amount: 5,
        evolve_progression: 1.5f64.to_bits(),
        augment_evolve_ids: vec![0, 99],
        total_item_count: 3,
        ..Default::default()
    };
    let trade = TradeData {
        items: vec![Some(ItemInfo {
            id: 1001,
            charges: 1,
            name: "Thing".into(),
            ext: Some(Box::new(ext)),
            ..Default::default()
        })],
        ..Default::default()
    };
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host
        .calls()
        .into_iter()
        .find(|c| c.starts_with("say"))
        .unwrap_or_default();
    assert!(
        said.contains("7truetrue,1|a^1^^b^2^,5/1.5/99,3120,"),
        "{said}"
    );
    // IsEquipable(race, class) is false on this stub; the slot form reads the slot mask (13 yes, 14 no)
    assert!(said.contains("falsetruefalsefalse"), "{said}");
    assert!(
        said.ends_with("1001false None") || said.contains("1001false"),
        "{said}"
    );
}

#[test]
fn w4e_item_inst_setters_write_back_to_the_inventory_slot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local inv = e.other:GetInventory()
  local it = inv:GetItem(13)
  it:SetCharges(5)
  it:SetColor(255)
  it:SetAttuned(true)
  it:SetCustomData("a", 3)
  it:SetCustomData("b", "x")
  it:DeleteCustomData("b")
  it:SetPrice(40)
  e.self:Say(it:GetCharges() .. " " .. it:GetColor() .. " " .. tostring(it:IsAttuned()) .. " "
    .. it:GetCustomData("a") .. "|" .. it:GetCustomData("b") .. "|")
  inv:GetItem(14):SetCharges(9)
  inv:DeleteItem(13, 2)
  local c = it:Clone()
  c:SetCharges(1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .contains(&"say 7 5 255 true 3|| None".to_string()),
        "{:?}",
        host.calls()
    );
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::ItemSet {
                slot,
                bag,
                key,
                num,
                text,
                ..
            } => Some((slot, bag, key, num, text)),
            _ => None,
        })
        .collect();
    let e = String::new;
    assert_eq!(
        sets,
        vec![
            (13, -1, "SetCharges", 5, e()),
            (13, -1, "SetColor", 255, e()),
            (13, -1, "SetAttuned", 1, e()),
            (13, -1, "SetCustomData", 0, "a^3".to_string()),
            (13, -1, "SetCustomData", 0, "b^x".to_string()),
            (13, -1, "DeleteCustomData", 0, "b".to_string()),
            (13, -1, "SetPrice", 40, e()),
        ]
    );
    assert!(host.actions().contains(&HostAction::InvDelete {
        client: CLIENT,
        slot: 13,
        quantity: 2
    }));
}

#[test]
fn summon_item_into_inventory_and_account_name() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SummonItemIntoInventory({ item_id = 18471, charges = -1 })
  e.other:SummonItemIntoInventory({ item_id = 1001, charges = 5, augment_two = 7, attuned = true })
  e.other:SummonItemIntoInventory({ charges = 1 })
  e.self:Say("acct [" .. e.other:AccountName() .. "]")
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let summons: Vec<HostAction> = host
        .actions()
        .into_iter()
        .filter(|a| matches!(a, HostAction::SummonItemIntoInventory { .. }))
        .collect();
    assert_eq!(
        summons,
        vec![
            HostAction::SummonItemIntoInventory {
                client: 3,
                item_id: 18471,
                charges: -1,
                augments: [0; 6],
                attuned: false,
            },
            HostAction::SummonItemIntoInventory {
                client: 3,
                item_id: 1001,
                charges: 5,
                augments: [0, 7, 0, 0, 0, 0],
                attuned: true,
            },
        ]
    );
    assert!(
        host.calls().iter().any(|c| c.contains("acct []")),
        "{:?}",
        host.calls()
    );
}

/// `eq.send_mail`, `eq.remove_item` and `eq.send_parcel` (lua_general.cpp): the mail, the removal and the delivery
/// are zone actions, the parcel's row is a data call, a refused parcel (or a table without a recipient, an item or a
/// quantity, or no table at all) answers false.
#[test]
fn mail_remove_item_and_parcel_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.send_mail("Bob", "Alice", "Hello", "The body")
  eq.remove_item(1001)
  eq.remove_item(1002, 3)
  local a = eq.send_parcel({name = "Bob", item_id = 5, quantity = 2, from_name = "Alice", note = "n", augment_two = 9})
  local b = eq.send_parcel({name = "Nobody", item_id = 5, quantity = 1})
  local c = eq.send_parcel({item_id = 5, quantity = 1})
  local d = eq.send_parcel({name = "Bob", item_id = 5})
  local f = eq.send_parcel(5)
  e.self:Say(tostring(a) .. tostring(b) .. tostring(c) .. tostring(d) .. tostring(f))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "go", 0, &[]);
    assert_eq!(host.calls(), vec!["say 7 truefalsefalsefalsefalse None"]);
    assert_eq!(
        host.actions(),
        vec![
            HostAction::SendMail {
                to: "Bob".into(),
                from: "Alice".into(),
                subject: "Hello".into(),
                message: "The body".into(),
            },
            HostAction::RemoveItem {
                client: CLIENT,
                item_id: 1001,
                quantity: 1,
            },
            HostAction::RemoveItem {
                client: CLIENT,
                item_id: 1002,
                quantity: 3,
            },
            HostAction::ParcelDelivery {
                slot: 4,
                to: "Bob".into(),
            },
        ]
    );
    let log = host.data_log.borrow().join(
        "
",
    );
    assert!(log.contains("ParcelInsert { name: \"Bob\", character_id: 0, item_id: 5, quantity: 2, augments: [0, 9, 0, 0, 0, 0], from_name: \"Alice\", note: \"n\", max_items: 50 }"), "{log}");
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

/// `Client:PutItemInInventory(slot, inst)` and `Client:DecreaseByID(item, quantity)`: the put goes to the zone with the
/// instance's item, the decrease answers false when the client holds fewer and acts otherwise.
#[test]
fn put_item_in_inventory_and_decrease_by_id_act() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local inst = c:GetInventory():GetItem(13)
  e.self:Say(tostring(c:PutItemInInventory(23, inst)) .. tostring(c:DecreaseByID(31337, 3)) .. tostring(c:DecreaseByID(31337, 9)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec!["item_at 3 13 None", "say 7 truetruefalse None"]
    );
    let acts = host.actions();
    assert!(
        matches!(
            acts.as_slice(),
            [
                HostAction::PutItemInInventory {
                    client: CLIENT,
                    slot: 23,
                    ..
                },
                HostAction::DecreaseByID {
                    client: CLIENT,
                    item_id: 31337,
                    quantity: 3
                }
            ]
        ),
        "{acts:?}"
    );
}

/// `Inventory:PutItem` / `PushCursor` / `PopItem` / `SwapItem` (the raw profile calls, in memory only), `Client:DropItem`
/// and `Object:DeleteItem`: the answers come from the inventory as the event found it, the changes go out as actions,
/// a null instance, an empty slot and a swap that cannot be done do nothing.
#[test]
fn raw_inventory_mutators_drop_item_and_object_delete_item_act() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local inv = c:GetInventory()
  local inst = inv:GetItem(13)
  local none = inv:GetItem(99)
  local out = {}
  table.insert(out, inv:PutItem(23, inst))
  table.insert(out, inv:PutItem(5, inst))
  table.insert(out, inv:PutItem(23, none))
  table.insert(out, inv:PushCursor(inst))
  table.insert(out, inv:PushCursor(none))
  table.insert(out, inv:PopItem(13):GetID())
  table.insert(out, inv:PopItem(14):GetID())
  table.insert(out, tostring(inv:SwapItem(23, 24)))
  table.insert(out, tostring(inv:SwapItem(1, 2)))
  c:DropItem(33)
  eq.get_entity_list():GetObjectByID(20):DeleteItem(3)
  e.self:Say(table.concat(out, " "))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls().last().unwrap(),
        "say 7 23 -1 0 33 0 100 0 true false None"
    );
    use crate::{HostAction as A, ObjectOp};
    let augments = [0, 300, 0, 0, 0, 0];
    assert_eq!(
        host.actions(),
        vec![
            A::InvPut {
                data: None,
                client: CLIENT,
                slot: 23,
                item_id: 100,
                charges: 1,
                augments,
                attuned: false
            },
            A::InvPut {
                data: None,
                client: CLIENT,
                slot: 5,
                item_id: 100,
                charges: 1,
                augments,
                attuned: false
            },
            A::InvPushCursor {
                data: None,
                client: CLIENT,
                item_id: 100,
                charges: 1,
                augments,
                attuned: false
            },
            A::InvPop {
                client: CLIENT,
                slot: 13
            },
            A::InvSwap {
                client: CLIENT,
                source: 23,
                dest: 24
            },
            A::DropItem {
                client: CLIENT,
                slot: 33
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::DeleteItem(3)
            },
        ]
    );
}

#[test]
fn augment_slot_checks_follow_the_socket_types() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  local i = e.trade.item1
  e.self:Say(table.concat({tostring(eq.do_augment_slots_match(500, 502)),
    tostring(eq.do_augment_slots_match(500, 503)), eq.does_augment_fit(i, 501),
    eq.does_augment_fit_slot(i, 501, 0), eq.does_augment_fit_slot(i, 501, 1),
    eq.does_augment_fit(e.trade.item2, 501)}, ","))
end"#,
    );
    let trade = TradeData {
        items: vec![Some(item(500, 1)), None, None, None],
        ..Default::default()
    };
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("true,false,0,0,-1,-1"), "{calls}");
}

/// eq.collect_items(item, remove): the zone's count of the initiator's items; remove deletes them (only
/// when there is something to delete). Before, the function did not exist.
#[test]
fn collect_items_counts_and_asks_to_remove() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.collect_items(1001, false)) .. " " .. tostring(eq.collect_items(1001, true)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the test host has no count: nothing to remove
    assert!(host.actions().is_empty(), "{:?}", host.actions());
    assert!(
        host.calls().iter().any(|c| c.contains("0 0")),
        "{:?}",
        host.calls()
    );
}

/// eq.summon_all_player_corpses(char_id, x, y, z, h): the character's corpses to the spot; nothing for
/// character 0. Before, the function did not exist.
#[test]
fn summon_all_player_corpses_asks_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.summon_all_player_corpses(9, 1, 2, 3, 4)
  eq.summon_all_player_corpses(0, 1, 2, 3, 4)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::SummonAllCorpses {
            char_id: 9,
            pos: [1.0, 2.0, 3.0, 4.0]
        }]
    );
}

/// Client:GetCorpseItemAt asks for the corpse's slot; corpse 0 is 0 without a lookup.
/// Before, the method was missing.
#[test]
fn corpse_item_at_looks_up_the_slot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.other:GetCorpseItemAt(0, 1) .. " " .. e.other:GetCorpseItemAt(31, 2))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let log = host.data_log.borrow().join("|");
    assert_eq!(log.matches("corpse_item_at").count(), 1, "{log}");
    assert!(log.contains("id: 31") && log.contains("\"2\""), "{log}");
}

/// Client:UseAugmentContainer asks the zone to run the sealer bag of that slot. Before, the method was missing.
#[test]
fn use_augment_container_asks_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:UseAugmentContainer(25)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().contains(&HostAction::MobOp {
        id: CLIENT,
        op: MobOp::UseAugmentContainer(25),
    }));
}

#[test]
fn get_item_stat_reads_the_augment_slots_of_the_c_item_table() {
    // GetItemStatValue's augslotNtype / augslotNvisible are AugSlotType[N-1] / AugSlotVisible[N-1] (six slots);
    // Lua_Item has no property of those names
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({eq.get_item_stat(500, "augslot1type"), eq.get_item_stat(503, "AugSlot1Type"),
    eq.get_item_stat(500, "augslot2type"), eq.get_item_stat(500, "augslot7type"), eq.get_item_stat(500, "augslot0type")}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("7,3,0,0,0"),
        "{:?}",
        host.calls()
    );
}
