//! Tests: hand-ins, trades and rewards.

use super::*;

/// The reward's coin is added with `update_client` false, as `Client::QuestReward`: the reward window carries it.
/// Before, an OP_MoneyUpdate went out too.
#[test]
fn trade_table_has_items_and_coin() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  local t = e.trade
  e.self:Say(t.item1:GetID() .. " " .. t.item1:GetCharges() .. " " .. tostring(t.item2.valid) .. " " ..
    tostring(t.item2.null) .. " " .. t.item2:GetID() .. " " .. tostring(t.item5 == nil) .. " " ..
    t.platinum .. "/" .. t.gold .. "/" .. t.silver .. "/" .. t.copper .. " " .. e.other:GetName())
  e.other:SummonItem(t.item1:GetID())
  e.other:QuestReward(e.self, 1, 2, 3, 4, 0, 99)
end"#,
    );
    let trade = TradeData {
        items: vec![Some(item(1001, 3)), None, None, None],
        platinum: 4,
        gold: 3,
        silver: 2,
        copper: 1,
    };
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    // the 4 trade slots in order (an empty one is a null ItemInst), then the filled ones again
    // (item5 here), as FinishTrade's item_list; the summoned 1001 and the coin given as reward
    // count as returned by the script, so nothing else goes back
    assert_eq!(
        host.calls(),
        vec![
            "say 7 1001 3 false true 0 false 4/3/2/1 mob3 None",
            "summon 3 1001 -1 [0, 0, 0, 0, 0]",
        ]
    );
    // the experience comes with the reward window (Client::QuestReward)
    assert_eq!(
        host.actions(),
        vec![
            HostAction::AddMoneyToPP {
                client: 3,
                copper: 1,
                silver: 2,
                gold: 3,
                platinum: 4,
                update_client: false
            },
            HostAction::QuestReward {
                client: 3,
                target: NPC,
                coin: [1, 2, 3, 4],
                items: [0; 8],
                exp: 99,
                faction: false,
                reward_faction: (0, 0),
            }
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

/// Client:QuestReward(target, table): the items list (up to the first nil) and a {faction, amount} pair go to
/// the reward; the legacy faction flag of the positional form too. Before, the faction and the reward window
/// were left out.
#[test]
fn quest_reward_table_items_and_faction() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:QuestReward(e.self, {exp = 5, items = {11, 12}, faction = {77, 10}})
  e.other:QuestReward(e.self, 0, 0, 0, 0, 13, 0, true)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let rewards: Vec<HostAction> = host
        .actions()
        .into_iter()
        .filter(|a| matches!(a, HostAction::QuestReward { .. }))
        .collect();
    assert_eq!(
        rewards,
        vec![
            HostAction::QuestReward {
                client: CLIENT,
                target: NPC,
                coin: [0; 4],
                items: [11, 12, -1, -1, -1, -1, -1, -1],
                exp: 5,
                faction: false,
                reward_faction: (77, 10),
            },
            HostAction::QuestReward {
                client: CLIENT,
                target: NPC,
                coin: [0; 4],
                items: [13, 0, 0, 0, 0, 0, 0, 0],
                exp: 0,
                faction: true,
                reward_faction: (0, 0),
            }
        ]
    );
    // Client::QuestReward puts its items in with SummonItemIntoInventory (charges -1)
    let summoned: Vec<u32> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::SummonItemIntoInventory {
                item_id, charges, ..
            } => {
                assert_eq!(charges, -1);
                Some(item_id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(summoned, vec![11, 12, 13]);
}

/// The hand-in helpers of the quests' `lua_modules/items.lua` (check_turn_in / return_items),
/// written out so the test runs the same calls: every `itemN` of the trade, then CheckHandin with
/// item1..item4 (reading `.valid`), and ReturnHandinItems.
const ITEMS_LUA: &str = r#"
local function check_turn_in(trade, trade_check)
  local handin_data = {}
  for key, value in pairs(trade) do
    if string.find(key, "item") then
      local item_id = value:GetID()
      if item_id ~= nil and item_id ~= 0 then
        handin_data[item_id] = (handin_data[item_id] or 0) + 1
      end
    end
  end
  local item_data = {}
  for x = 1, 4 do
    local inst = trade["item" .. x]
    if inst.valid then item_data[x] = inst end
  end
  local required_data = {}
  for i = 1, 4 do
    local item_id = trade_check["item" .. i]
    if item_id ~= nil and item_id ~= 0 then
      required_data[item_id] = (required_data[item_id] or 0) + 1
    end
  end
  for _, c in ipairs({ "platinum", "gold", "silver", "copper" }) do
    if trade_check[c] ~= nil and trade_check[c] ~= 0 then required_data[c] = trade_check[c] end
    if trade[c] ~= nil and trade[c] ~= 0 then handin_data[c] = trade[c] end
  end
  return trade.self:CheckHandin(trade.other, handin_data, required_data, item_data)
end
local function return_items(npc, client) npc:ReturnHandinItems(client) end
"#;

fn trade_of(items: [Option<ItemInfo>; 4], platinum: u32) -> TradeData {
    TradeData {
        items: items.to_vec(),
        platinum,
        ..Default::default()
    }
}

#[test]
fn hand_in_takes_the_required_items_and_returns_the_rest() {
    let (q, host, _d) = setup(&format!(
        r#"{ITEMS_LUA}
function event_trade(e)
  if check_turn_in(e.trade, {{item1 = 1001}}) then
    e.self:Say("thanks")
    e.other:SummonItem(5000)
  end
  return_items(e.self, e.other)
end"#
    ));
    // 1001 in slot 2 (what the quest wants) and 1002 in slot 0 (not wanted)
    let trade = trade_of([Some(item(1002, 0)), None, Some(item(1001, 0)), None], 0);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            "say 7 thanks None",
            "summon 3 5000 -1 [0, 0, 0, 0, 0]",
            "say 7 I have no need for this mob, you can have it back. None",
        ]
    );
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(0, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 0
        }]
    );
}

#[test]
fn eq_handin_checks_the_running_npc_and_its_initiator() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  e.self:Say(tostring(eq.handin({[1001] = 1})) .. " " .. tostring(eq.handin({[1001] = 1}))
    .. " " .. tostring(eq.handin("x")))
end
function event_say(e)
  e.self:Say("say " .. tostring(eq.handin({[1001] = 1})))
end"#,
    );
    let trade = trade_of([Some(item(1002, 0)), None, Some(item(1001, 0)), None], 0);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    // the second call finds 1001 already taken out of the bucket
    assert_eq!(c[0], "say 7 true false false None");
    // FinishTrade (Items:AlwaysReturnHandins) gives back what was not taken
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(0, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 0
        }]
    );
    // outside a trade nothing was handed in
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert_eq!(host.calls().last().unwrap(), "say 7 say false None");
}

#[test]
fn a_failed_hand_in_gives_back_items_and_coin_once() {
    let (q, host, _d) = setup(&format!(
        r#"{ITEMS_LUA}
function event_trade(e)
  if check_turn_in(e.trade, {{item1 = 1001, item2 = 1001}}) then
    e.self:Say("never")
  end
  return_items(e.self, e.other)
end"#
    ));
    let trade = trade_of([None, Some(item(1001, 0)), None, None], 7);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // returned by the script: FinishTrade does not return again
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(1, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 7
        }]
    );
    assert_eq!(
        host.calls(),
        vec!["say 7 I have no need for this mob, you can have it back. None"]
    );
}

/// Every way a script gives coin ends in Client::AddMoneyToPP, which sets m_external_handin_money_returned:
/// ReturnHandinItems must not pay the handed coin a second time.
#[test]
fn coin_a_script_gave_back_is_not_returned_again() {
    for refund in [
        "AddMoneyToPP(0, 0, 0, 7)",
        "AddMoneyToPP(0, 0, 0, 7, true)",
        "AddPlatinum(7)",
        "AddPlatinum(7, true)",
        "CashReward(0, 0, 0, 7)",
        "GiveCash(0, 0, 0, 7)",
        "QuestReward(e.self, 0, 0, 0, 7)",
    ] {
        let (q, host, _d) = setup(&format!("function event_trade(e) e.other:{refund} end"));
        let trade = trade_of([None, None, None, None], 7);
        q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
        assert!(q.errors().is_empty(), "{refund}: {:?}", q.errors());
        let actions = host.actions();
        // QuestReward also sends its reward window
        let n = 1 + usize::from(refund.starts_with("QuestReward"));
        assert_eq!(actions.len(), n, "{refund}: {actions:?}");
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, HostAction::ReturnHandin { .. })),
            "{refund}: {actions:?}"
        );
    }
    // the note is for this trade only: coin handed to a script that gives nothing comes back
    let (q, host, _d) = setup(
        r#"function event_say(e) e.other:AddMoneyToPP(0, 0, 0, 7) end
function event_trade(e) end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    let trade = trade_of([None, None, None, None], 7);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(
        host.actions()
            .iter()
            .any(|a| matches!(a, HostAction::ReturnHandin { platinum: 7, .. }))
    );
}

/// A script that calls return_items twice gets its items and coin back once (npc.cpp:4704-4726: the coin goes back
/// through AddMoneyToPP, which notes it).
#[test]
fn returning_a_hand_in_twice_gives_the_coin_once() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  e.self:ReturnHandinItems(e.other)
  e.self:ReturnHandinItems(e.other)
end"#,
    );
    let trade = trade_of([Some(item(1001, 0)), None, None, None], 7);
    for _ in 0..2 {
        let before = host.actions().len();
        q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
        assert!(q.errors().is_empty(), "{:?}", q.errors());
        assert_eq!(
            host.actions()[before..],
            [HostAction::ReturnHandin {
                npc: 7,
                client: 3,
                items: vec![(0, None)],
                copper: 0,
                silver: 0,
                gold: 0,
                platinum: 7
            }]
        );
    }
}

#[test]
fn a_script_that_keeps_everything_still_returns_through_finish_trade() {
    // no return_items in the script: FinishTrade returns what no hand-in used
    // (Items:AlwaysReturnHandins, default true)
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  e.self:Say("hm")
end"#,
    );
    let trade = trade_of([Some(item(1001, 0)), None, None, None], 0);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(0, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 0
        }]
    );

    // with the rule off, what the script leaves is gone
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  e.self:Say("hm")
end"#,
    );
    host.rules
        .borrow_mut()
        .insert("Items:AlwaysReturnHandins".into(), "false".into());
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(host.actions().is_empty());
}

#[test]
fn an_npc_without_event_trade_gives_everything_back() {
    let (q, host, _d) = setup("function event_say(e) end");
    let mut stack = item(13073, 20);
    stack.stackable = true;
    let trade = trade_of([None, None, None, Some(stack)], 2);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(3, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 2
        }]
    );
}

/// NPC::CheckHandin of a guildmaster: the warrior guildmaster (class 20) trains the warrior the tome it takes
/// and keeps it; to a cleric it says it will not train, the requirement fails and the tome goes back.
#[test]
fn a_guildmaster_trains_a_tome_of_its_own_class() {
    let script = r#"function event_trade(e)
  e.self:Say(tostring(e.self:CheckHandin(e.other, {}, {[9001] = 1}, {e.trade.item1})))
end"#;
    for (client_class, met) in [(1u8, true), (2, false)] {
        let (q, host, _d) = setup(script);
        for (id, kind, class) in [
            (NPC, EntKind::Npc, 20),
            (CLIENT, EntKind::Client, client_class),
        ] {
            host.mobs.borrow_mut().insert(
                id,
                MobInfo {
                    kind: Some(kind),
                    name: "x".into(),
                    class,
                    ..Default::default()
                },
            );
        }
        let trade = trade_of([Some(item(9001, 0)), None, None, None], 0);
        q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
        assert!(q.errors().is_empty(), "{:?}", q.errors());
        let calls = host.calls();
        let trained = host.actions().iter().any(|a| {
            matches!(a, HostAction::MobOp { id: CLIENT, op: crate::MobOp::Set { key: "TrainDisc", args } } if args[0] == 9001.0)
        });
        assert_eq!(trained, met, "{:?}", host.actions());
        let returned = host
            .actions()
            .iter()
            .any(|a| matches!(a, HostAction::ReturnHandin { items, .. } if !items.is_empty()));
        assert_eq!(returned, !met, "{:?}", host.actions());
        assert_eq!(
            calls.iter().any(|c| c.contains("I will not train you")),
            !met,
            "{calls:?}"
        );
        assert!(
            calls.iter().any(|c| c.contains(&format!(" {met} "))),
            "{calls:?}"
        );
    }
}

#[test]
fn check_handin_on_a_client_is_a_nil_method() {
    let (q, _host, _d) = setup(
        r#"function event_trade(e)
  e.other:CheckHandin(e.other, {}, {}, {})
end"#,
    );
    q.event_npc_trade(
        NPC,
        EntRef::client(CLIENT),
        &trade_of([None, None, None, None], 0),
    );
    assert!(
        q.errors()
            .iter()
            .any(|e| e.contains("attempt to call method 'CheckHandin' (a nil value)")),
        "{:?}",
        q.errors()
    );
}

#[test]
fn a_coin_hand_in_claimed_after_a_failed_item_check_is_not_returned() {
    // an item check that fails first, then the coin claimed whole (the exact fee, 5pp)
    let (q, host, _d) = setup(&format!(
        r#"{ITEMS_LUA}
function event_trade(e)
  if check_turn_in(e.trade, {{item1 = 1001, item2 = 1001}}) then
    e.self:Say("items")
  elseif e.trade.platinum >= 5 then
    if check_turn_in(e.trade, {{platinum = e.trade.platinum, gold = e.trade.gold, silver = e.trade.silver, copper = e.trade.copper}}) then
      e.self:Say("paid")
    end
  end
  return_items(e.self, e.other)
end"#
    ));
    let trade = trade_of([None, None, None, None], 5);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 paid None"]);
    assert!(host.actions().is_empty(), "{:?}", host.actions());
}
