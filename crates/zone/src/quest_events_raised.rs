//! Tests of the quest events that were never raised before WP-EV, each through a real script and the
//! real code path of the zone: `EVENT_ATTACK`, `EVENT_AGGRO_SAY`, the item click events of the player
//! script, `EVENT_DESTROY_ITEM` and `_CLIENT`. (The augment events are tested in `augments.rs`, the weapon
//! proc in `procs.rs`, the alt currency merchant events in `alt_currency.rs`; the field tables of all of
//! them in `eq-quest-lua`.)

use std::path::PathBuf;
use std::sync::Arc;

use eq_formulas::combat::DamageHitInfo;

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::inventory::MoveItem;
use crate::inventory_profile::invslot;
use crate::item_data::ItemDataExt;
use crate::item_instance::{ItemInstance, Serials, test_item};
use crate::npc::Npc;
use crate::npc_types::NpcType;

/// A zone with one client and one NPC, and the script files (relative path, text) of a quest directory.
pub(crate) fn world(files: &[(&str, &str)]) -> (Server, u16, u16, PathBuf) {
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = b"Hero".to_vec();
    c.current_hp = 100;
    c.max_hp = 100;
    let cid = s.entity.add_client(c);
    let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
    n.max_hp = 1000;
    n.current_hp = 1000;
    let nid = s.add_npc(n);
    let dir = scripts(&mut s, files);
    (s, cid, nid, dir)
}

/// Writes the files to a fresh quest directory and starts the quests of `s` on it.
pub(crate) fn scripts(s: &mut Server, files: &[(&str, &str)]) -> PathBuf {
    let dir = write_files(files);
    s.quests = Some(crate::quest::Quests::start(
        vec![dir.clone()],
        vec![],
        "qeynos2",
        0,
        s.spells.valid(),
        std::collections::HashMap::new(),
        (2, 0, "North Qeynos".into()),
        None,
    ));
    dir
}

/// Writes the files to a fresh directory.
pub(crate) fn write_files(files: &[(&str, &str)]) -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "zz_events_raised_{}_{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    dir
}

/// A variable a script set on a mob (`SetEntityVariable`).
pub(crate) fn var(s: &Server, id: u16, k: &str) -> Option<String> {
    s.quest_prox.npc_vars.get(&(id, k.to_string())).cloned()
}

/// Upstream Lua hears no EVENT_ATTACK (`ConvertLuaEvent`, lua_parser.cpp:1599-1601); an engaged NPC that is spoken to
/// gets EVENT_AGGRO_SAY (message, language) instead of EVENT_SAY. Before, `event_attack` ran.
#[tokio::test]
async fn attack_is_no_lua_event_and_aggro_say_reaches_the_npc_script() {
    let (mut s, cid, nid, dir) = world(&[(
        "global/global_npc.lua",
        "function event_attack(e) e.self:SetEntityVariable('atk', 'x') end\n\
         function event_say(e) e.self:SetEntityVariable('say', e.message .. ':' .. e.language) end\n\
         function event_aggro_say(e) e.self:SetEntityVariable('aggro', e.message .. ':' .. e.language) end\n",
    )]);
    s.entity.clients.get_mut(&cid).unwrap().combat.target = Some(nid);
    // not engaged: a plain say
    s.quest_say(cid, b"hail", 3);
    s.quest_flush().await;
    assert_eq!(var(&s, nid, "say").as_deref(), Some("hail:3"));
    assert_eq!(var(&s, nid, "aggro"), None);
    let hit = DamageHitInfo {
        damage_done: 10,
        skill: 8,
        ..Default::default()
    };
    // a hit 12 seconds after the spawn, when the zone raises the event
    crate::timer::set_for_test(20_000);
    s.apply_damage(cid, nid, &hit, None, false).await;
    s.quest_flush().await;
    assert_eq!(var(&s, nid, "atk"), None);
    // engaged: the same words are an aggro say
    s.entity
        .npcs
        .get_mut(&nid)
        .unwrap()
        .combat
        .hate
        .add(cid, 100, 0);
    assert!(s.entity.npcs[&nid].is_engaged());
    s.quest_say(cid, b"stop", 5);
    s.quest_flush().await;
    assert_eq!(var(&s, nid, "aggro").as_deref(), Some("stop:5"));
    assert_eq!(var(&s, nid, "say").as_deref(), Some("hail:3"));
    let _ = std::fs::remove_dir_all(dir);
}

/// EVENT_ATTACK, for a server that keeps the name (`lua_own_event_names`), fires on a hit that comes after 12 quiet
/// seconds: the timer starts with the NPC and restarts with every hit (attack.cpp:2437-2442).
#[tokio::test]
async fn attack_fires_again_only_after_12_quiet_seconds() {
    let (mut s, cid, nid, dir) = world(&[(
        "global/global_npc.lua",
        "function event_attack(e)\n\
           e.self:SetEntityVariable('atk', (e.self:GetEntityVariable('atk') or '') .. 'x')\n\
           e.self:SetEntityVariable('by', tostring(e.other.valid))\n\
         end\n",
    )]);
    s.hooks = Arc::new(crate::quest_snap_tests::OwnNames);
    s.quests.as_ref().unwrap().set_own_event_names(true);
    let hit = DamageHitInfo {
        damage_done: 10,
        skill: 8,
        ..Default::default()
    };
    // its first hit within 12 seconds of the spawn raises nothing
    crate::timer::set_for_test(5_000);
    s.apply_damage(cid, nid, &hit, None, false).await;
    s.quest_flush().await;
    assert_eq!(var(&s, nid, "atk"), None);
    crate::timer::set_for_test(20_000);
    s.apply_damage(cid, nid, &hit, None, false).await;
    s.quest_flush().await;
    assert_eq!(var(&s, nid, "atk").as_deref(), Some("x"));
    assert_eq!(var(&s, nid, "by").as_deref(), Some("true"));
    // a second hit in the same frame, and one 5 seconds later: the timer restarts with each
    s.apply_damage(cid, nid, &hit, None, false).await;
    crate::timer::set_for_test(25_000);
    s.apply_damage(cid, nid, &hit, None, false).await;
    s.quest_flush().await;
    assert_eq!(var(&s, nid, "atk").as_deref(), Some("x"));
    // 14 seconds after the one that raised it, 9 after the last hit
    crate::timer::set_for_test(34_000);
    s.apply_damage(cid, nid, &hit, None, false).await;
    s.quest_flush().await;
    assert_eq!(var(&s, nid, "atk").as_deref(), Some("x"));
    // 13 seconds after the last one
    crate::timer::set_for_test(47_500);
    s.apply_damage(cid, nid, &hit, None, false).await;
    s.quest_flush().await;
    assert_eq!(var(&s, nid, "atk").as_deref(), Some("xx"));
    let _ = std::fs::remove_dir_all(dir);
}

fn thing(id: u32) -> ItemInstance {
    ItemInstance::create_base(
        test_item(id, |d| {
            d.Slots = u32::MAX;
            d.Click.Effect = 4321;
        }),
        1,
        &mut Serials::default(),
    )
}

/// EVENT_ITEM_CLICK_CLIENT and EVENT_ITEM_CLICK_CAST_CLIENT: the slot, the item, its click spell; the
/// answer of the cast event replaces the item script's.
#[tokio::test]
async fn item_clicks_reach_the_player_script() {
    let (mut s, cid, _, dir) = world(&[
        (
            "global/player.lua",
            "function event_item_click_client(e)\n\
               e.self:SetEntityVariable('click', e.slot_id .. ':' .. e.item_id .. ':' .. e.item_name .. ':' .. e.spell_id .. ':' .. e.item:GetID())\n\
             end\n\
             function event_item_click_cast_client(e)\n\
               e.self:SetEntityVariable('cast', e.slot_id .. ':' .. e.item_id)\n\
               return 7\n\
             end\n",
        ),
        (
            "global/items/9100.lua",
            "function event_item_click_cast(e) return 0 end\n",
        ),
    ]);
    let inst = thing(9100);
    let mut src = crate::item_data::DbItems::default();
    src.insert(*inst.item);
    s.items.source = Box::new(src);
    let name = inst.item.name();
    // a click: the player script sees it (the result does not matter)
    assert!(!s.quest_item_click(cid, &inst, crate::quest::Event::ItemClick, 23));
    s.quest_flush().await;
    assert_eq!(
        var(&s, cid, "click"),
        Some(format!("23:9100:{name}:4321:9100"))
    );
    // the cast: the item script said 0, the player script says 7 and wins
    assert!(s.quest_item_click(cid, &inst, crate::quest::Event::ItemClickCast, 24));
    s.quest_flush().await;
    assert_eq!(var(&s, cid, "cast").as_deref(), Some("24:9100"));
    let _ = std::fs::remove_dir_all(dir);
}

/// EVENT_DESTROY_ITEM (the item's script) and EVENT_DESTROY_ITEM_CLIENT (the player's) when the client
/// destroys the item on its cursor.
#[tokio::test]
async fn destroying_the_cursor_item_raises_the_destroy_events() {
    let (mut s, cid, _, dir) = world(&[
        (
            "global/player.lua",
            "function event_destroy_item_client(e)\n\
               e.self:SetEntityVariable('gone', e.item_id .. ':' .. e.quantity .. ':' .. e.item:GetID())\n\
             end\n",
        ),
        (
            "global/items/9101.lua",
            "function event_destroy_item(e) e.owner:SetEntityVariable('item_gone', tostring(e.self:GetID())) end\n",
        ),
    ]);
    let inst = thing(9101);
    s.entity
        .clients
        .get_mut(&cid)
        .unwrap()
        .items
        .inv
        .put_item(invslot::slotCursor, inst);
    let mut mi = MoveItem {
        from_slot: invslot::slotCursor as u32,
        to_slot: u32::MAX,
        number_in_stack: 0,
    };
    s.swap_item(cid, &mut mi).await;
    s.quest_flush().await;
    assert_eq!(var(&s, cid, "gone").as_deref(), Some("9101:1:9101"));
    assert_eq!(var(&s, cid, "item_gone").as_deref(), Some("9101"));
    assert!(
        s.entity.clients[&cid]
            .items
            .inv
            .get(invslot::slotCursor)
            .is_none()
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// EVENT_MERCHANT_BUY, EVENT_MERCHANT_SELL and EVENT_MERCHANT_PRESELL (an answer of -1 cancels the sale):
/// the fields the scripts of a server read.
#[tokio::test]
async fn merchant_events_reach_the_player_script() {
    let (mut s, cid, nid, dir) = world(&[(
        "global/player.lua",
        "function event_merchant_buy(e)\n\
           e.self:SetEntityVariable('buy', e.npc_id .. ':' .. e.merchant_id .. ':' .. e.item_id .. ':' .. e.item_quantity .. ':' .. e.item_cost)\n\
         end\n\
         function event_merchant_sell(e)\n\
           e.self:SetEntityVariable('sell', e.npc_id .. ':' .. e.merchant_id .. ':' .. e.item_id .. ':' .. e.item_quantity .. ':' .. e.item_cost)\n\
         end\n\
         function event_merchant_presell(e)\n\
           e.self:SetEntityVariable('presell', e.slot_id .. ':' .. e.item_id .. ':' .. e.item_type .. ':' .. e.other:GetID() .. ':' .. e.item:GetID())\n\
           if e.item_id == 9200 then return -1 end\n\
           return 0\n\
         end\n",
    )]);
    s.quest_merchant_trade(cid, crate::quest::Event::MerchantBuy, [11, 22, 33, 2, 400]);
    s.quest_merchant_trade(cid, crate::quest::Event::MerchantSell, [11, 22, 34, 1, 50]);
    s.quest_flush().await;
    assert_eq!(var(&s, cid, "buy").as_deref(), Some("11:22:33:2:400"));
    assert_eq!(var(&s, cid, "sell").as_deref(), Some("11:22:34:1:50"));
    let veto = thing(9200);
    assert!(s.quest_merchant_presell(cid, nid, 30, &veto));
    assert_eq!(
        var(&s, cid, "presell"),
        Some(format!("30:9200:{}:{nid}:9200", veto.item.ItemType))
    );
    assert!(!s.quest_merchant_presell(cid, nid, 31, &thing(9201)));
    let _ = std::fs::remove_dir_all(dir);
}

// What a script asks for happens before any client's next packet, as upstream runs a script call at once. A
// client's packets of one frame are handled one after the other with no tick between them: here each pair goes
// through `handle_packet`, and `quest_flush` (the tick) comes only after.

const TAKEN: &str = "e.self:DeleteItemInInventory(23, 0, true)";

/// The client of `world`, carrying one item in slot 23.
fn carrying(script: &str) -> (Server, u16, PathBuf) {
    let (mut s, cid, _, dir) = world(&[("global/player.lua", script)]);
    let inst = thing(9100);
    let c = s.cl(cid).unwrap();
    c.character_id = 9;
    c.items.loaded = true;
    c.items.inv.put_item(23, inst);
    (s, cid, dir)
}

async fn move_item(s: &mut Server, cid: u16) {
    let mv: Vec<u8> = [23u32, 24, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    s.handle_packet(cid, eq_rof2::ops::OP_MoveItem, &mv).await;
}

/// OP_MoveItem of the item in slot 23 to slot 24, then the tick: where is it now?
async fn move_then_tick(s: &mut Server, cid: u16) -> (bool, bool) {
    move_item(s, cid).await;
    s.quest_flush().await;
    let inv = &s.entity.clients[&cid].items.inv;
    (inv.get(23).is_some(), inv.get(24).is_some())
}

fn say(text: &str) -> Vec<u8> {
    use eq_rof2::structs::emu::ChannelMessage_Struct;
    let mut cm: ChannelMessage_Struct = eq_rof2::pod::zeroed();
    cm.chan_num = u32::from(crate::chat::CHAN_SAY);
    let size = std::mem::size_of::<ChannelMessage_Struct>();
    let mut m = eq_rof2::pod::to_vec(&cm);
    m.truncate(std::mem::offset_of!(ChannelMessage_Struct, message));
    m.extend(text.as_bytes());
    m.push(0);
    m.resize(m.len().max(size), 0);
    m
}

/// The control: with no script acting, the move is made.
#[tokio::test]
async fn an_item_moves_when_no_script_takes_it() {
    let (mut s, cid, dir) = carrying("function event_say(e) end");
    assert_eq!(move_then_tick(&mut s, cid).await, (false, true));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_hash_command_script_has_acted_before_the_next_packet() {
    let (mut s, cid, dir) = carrying(&format!("function event_command(e) {TAKEN} end"));
    s.handle_packet(cid, eq_rof2::ops::OP_ChannelMessage, &say("#stash"))
        .await;
    assert_eq!(move_then_tick(&mut s, cid).await, (false, false));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_popup_response_script_has_acted_before_the_next_packet() {
    let (mut s, cid, dir) = carrying(&format!("function event_popup_response(e) {TAKEN} end"));
    let answer: Vec<u8> = [0u32, 7].iter().flat_map(|v| v.to_le_bytes()).collect();
    s.handle_packet(cid, eq_rof2::ops::OP_PopupResponse, &answer)
        .await;
    assert_eq!(move_then_tick(&mut s, cid).await, (false, false));
    let _ = std::fs::remove_dir_all(dir);
}

/// An event raised outside a packet (a timer, a signal, another client's action) before this client's packet.
#[tokio::test]
async fn a_script_action_already_waiting_is_done_before_the_packet() {
    let (mut s, cid, dir) = carrying(&format!("function event_say(e) {TAKEN} end"));
    s.quest_event_player(crate::quest::Event::Say, cid, "from elsewhere");
    assert_eq!(move_then_tick(&mut s, cid).await, (false, false));
    let _ = std::fs::remove_dir_all(dir);
}

/// Removing a client drops what is queued for it: it is done first, so what a script took is not still saved.
#[tokio::test]
async fn a_script_action_is_done_before_its_client_is_removed() {
    let mut saves = vec![];
    for script in [
        "function event_say(e) end".into(),
        format!("function event_say(e) {TAKEN} end"),
    ] {
        let (mut s, cid, dir) = carrying(&script);
        s.quest_event_player(crate::quest::Event::Say, cid, "from elsewhere");
        let before = s.writer.submitted(9);
        s.client_destroy(cid).await;
        saves.push(s.writer.submitted(9) - before);
        let _ = std::fs::remove_dir_all(dir);
    }
    assert_eq!(
        saves[1],
        saves[0] + 1,
        "the removal of the item is saved: {saves:?}"
    );
}

/// Kick, WorldKick and Disconnect leave the state change to the tick: run inside the packet loop they make the
/// client linkdead (90 s, not saved) and it is not dropped.
#[tokio::test]
async fn a_scripts_kick_waits_for_the_tick_and_the_client_is_saved_and_gone() {
    use crate::client::ClientState;
    for call in ["Kick", "WorldKick", "Disconnect"] {
        let (mut s, cid, dir) = carrying(&format!("function event_command(e) e.self:{call}() end"));
        s.handle_packet(cid, eq_rof2::ops::OP_ChannelMessage, &say("#leave"))
            .await;
        let state = s.entity.clients[&cid].client_state;
        assert!(
            !matches!(state, ClientState::Kicked | ClientState::Disconnected),
            "{call}: {state:?} inside the packet loop"
        );
        s.quest_flush().await;
        let before = s.writer.submitted(9);
        assert!(!s.client_process(cid).await, "{call}: the client stays");
        assert!(s.writer.submitted(9) > before, "{call}: not saved");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// C++ signals a mob once per AI pass: a script that signals itself runs once per tick, not per packet.
#[tokio::test]
async fn a_signal_from_a_script_waits_for_the_tick() {
    let (mut s, cid, dir) = carrying(
        "function event_say(e) e.self:Signal(1) end\n\
         function event_signal(e)\n\
           e.self:SetEntityVariable('n', (e.self:GetEntityVariable('n') or '') .. 'x')\n\
           e.self:Signal(1)\n\
         end",
    );
    s.quest_event_player(crate::quest::Event::Say, cid, "from elsewhere");
    move_item(&mut s, cid).await;
    assert_eq!(var(&s, cid, "n"), None);
    s.quest_flush().await;
    assert!(var(&s, cid, "n").is_some());
    let _ = std::fs::remove_dir_all(dir);
}

/// Hooks that count the packets they are offered, and take them.
struct Seen(std::sync::atomic::AtomicUsize);

impl crate::hooks::ZoneHooks for Seen {
    fn client_packet<'a>(
        &'a self,
        _z: &'a mut Server,
        _client: u16,
        _op: eq_rof2::EmuOp,
        _d: &'a [u8],
    ) -> crate::hooks::Fut<'a, bool> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async { true })
    }
}

/// The death gives the client a new entity id: its packet under the old one reaches no handler and no hook.
#[tokio::test]
async fn a_client_a_waiting_script_killed_has_its_packet_dropped() {
    let (mut s, cid, dir) =
        carrying("function event_say(e) e.self:Damage(e.self, 100000, 0, 4) end");
    s.cl(cid).unwrap().level = 20; // Character:DeathItemLossLevel: a corpse, so a new client id
    let seen = std::sync::Arc::new(Seen(Default::default()));
    s.hooks = seen.clone();
    s.quest_event_player(crate::quest::Event::Say, cid, "from elsewhere");
    let alive = s
        .handle_packet(cid, eq_rof2::ops::OP_MoveItem, &[0; 12])
        .await;
    assert!(!s.entity.clients.contains_key(&cid), "not killed");
    assert!(!alive);
    assert_eq!(seen.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A packet a hook handles is also followed by what its script asked for, and preceded by what waited.
#[tokio::test]
async fn a_packet_handled_by_a_hook_gets_the_waiting_actions_done_first() {
    let (mut s, cid, dir) = carrying(&format!("function event_say(e) {TAKEN} end"));
    s.hooks = std::sync::Arc::new(Seen(Default::default()));
    s.quest_event_player(crate::quest::Event::Say, cid, "from elsewhere");
    s.handle_packet(cid, eq_rof2::ops::OP_MoveItem, &[0; 12])
        .await;
    assert!(s.entity.clients[&cid].items.inv.get(23).is_none());
    let _ = std::fs::remove_dir_all(dir);
}

/// One client's packet has a script take another client's item: it is gone before that client's next packet.
#[tokio::test]
async fn a_script_takes_from_another_client_before_that_clients_packet() {
    let (mut s, cid, dir) = carrying(
        "function event_popup_response(e)\n\
           eq.get_entity_list():GetClientByName('Other'):DeleteItemInInventory(23, 0, true)\n\
         end\n\
         function event_say(e) end",
    );
    let mut other = crate::client::Client::new("127.0.0.1:2".parse().unwrap(), 0, &s.rules);
    other.name = b"Other".to_vec();
    other.client_state = crate::client::ClientState::Connected;
    other.items.loaded = true;
    other.items.inv.put_item(23, thing(9100));
    let other = s.entity.add_client(other);
    let answer: Vec<u8> = [0u32, 7].iter().flat_map(|v| v.to_le_bytes()).collect();
    s.handle_packet(cid, eq_rof2::ops::OP_PopupResponse, &answer)
        .await;
    assert_eq!(move_then_tick(&mut s, other).await, (false, false));
    let _ = std::fs::remove_dir_all(dir);
}

/// Two events of one packet's frame: the second one's actions come after the first one's.
#[tokio::test]
async fn the_actions_of_two_events_run_in_their_order() {
    let (mut s, cid, dir) = carrying(
        "function event_say(e) e.self:DeleteItemInInventory(23, 0, true) end\n\
         function event_popup_response(e) e.self:SummonItem(9101) end",
    );
    s.quest_event_player(crate::quest::Event::Say, cid, "from elsewhere");
    s.quest_event_player(crate::quest::Event::PopupResponse, cid, "7");
    let first: Vec<bool> = s
        .quest_pending
        .iter()
        .map(|a| matches!(a, crate::quest::Action::Summon(..)))
        .collect();
    assert_eq!(first, [false, true]);
    s.run_script_actions().await;
    assert!(s.entity.clients[&cid].items.inv.get(23).is_none());
    assert!(s.quest_pending.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// A trade's items that are waiting to come back are not left behind because no script action waits.
#[tokio::test]
async fn trade_items_waiting_to_return_come_back_before_the_next_packet() {
    let (mut s, cid, dir) = carrying("function event_say(e) end");
    let slot = crate::inventory_profile::invslot::TRADE_BEGIN;
    let c = s.cl(cid).unwrap();
    c.items.inv.put_item(slot, thing(9102));
    c.trade.return_items = true;
    s.handle_packet(cid, eq_rof2::ops::OP_PopupResponse, &[0; 8])
        .await;
    assert!(s.entity.clients[&cid].items.inv.get(slot).is_none());
    let _ = std::fs::remove_dir_all(dir);
}

/// Hooks that see whether the script's actions were done when the client is dropped, and queue one themselves.
struct Dropped(std::sync::atomic::AtomicBool);

impl crate::hooks::ZoneHooks for Dropped {
    fn client_dropped<'a>(&'a self, z: &'a mut Server, client: u16) -> crate::hooks::Fut<'a, ()> {
        let gone = z.entity.clients[&client].items.inv.get(23).is_none();
        self.0.store(gone, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async {})
    }
}

#[tokio::test]
async fn the_dropped_hook_sees_the_waiting_actions_done() {
    let (mut s, cid, dir) = carrying(&format!("function event_say(e) {TAKEN} end"));
    let hook = std::sync::Arc::new(Dropped(Default::default()));
    s.hooks = hook.clone();
    s.quest_event_player(crate::quest::Event::Say, cid, "from elsewhere");
    s.client_destroy(cid).await;
    assert!(hook.0.load(std::sync::atomic::Ordering::Relaxed));
    let _ = std::fs::remove_dir_all(dir);
}

/// A death run while the client is removed gives it a new id and the old one to its corpse: the corpse stays.
#[tokio::test]
async fn a_death_while_the_client_is_removed_leaves_its_corpse() {
    let (mut s, cid, dir) =
        carrying("function event_say(e) e.self:Damage(e.self, 100000, 0, 4) end");
    s.cl(cid).unwrap().level = 20;
    s.quest_event_player(crate::quest::Event::Say, cid, "from elsewhere");
    s.client_destroy(cid).await;
    assert!(
        s.entity.corpses.contains_key(&cid),
        "the corpse was taken away"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A queued action of a client that left is dropped: a later client may get the same entity id.
#[tokio::test]
async fn an_action_for_a_client_that_left_is_dropped() {
    let (mut s, cid, dir) = carrying("function event_say(e) e.self:Kick() end");
    s.quest_event_player(crate::quest::Event::Say, cid, "from elsewhere");
    s.client_destroy(cid).await;
    assert!(s.quest_pending.is_empty(), "{} left", s.quest_pending.len());
    let _ = std::fs::remove_dir_all(dir);
}

/// NPC::Death keeps the NPC object, its entity variables and timers, until after the death events
/// (attack.cpp:2492-3040); the entity is removed on the next process.
#[tokio::test(flavor = "current_thread")]
async fn a_dying_npc_keeps_its_variables_and_timers_through_the_death_events() {
    let (mut s, cid, nid, _dir) = world(&[
        (
            "global/global_npc.lua",
            r#"function event_death(e) e.self:SetEntityVariable("k", "v") eq.set_timer("t", 100000) end
local function seen(e) return e.self:GetEntityVariable("k") .. " " .. tostring(e.self:HasTimer("t")) end
function event_killed_merit(e) eq.get_zone():SetVariable("merit", seen(e)) end
function event_death_complete(e)
  eq.get_zone():SetVariable("complete", seen(e))
  -- the corpse has the NPC's id and none of its variables
  local c = e.corpse
  local empty = tostring(c:EntityVariableExists("k")) .. #c:GetEntityVariables()
  c:SetEntityVariable("k", "gone")
  c:ClearEntityVariables()
  local left = e.self:GetEntityVariable("k") .. #c:GetEntityVariables()
  c:SetEntityVariable("k", "c")
  eq.get_zone():SetVariable("corpse", table.concat({empty, left, e.self:GetEntityVariable("k"),
    c:GetEntityVariable("k"), #e.self:GetEntityVariables(), #c:GetEntityVariables()}, " "))
end"#,
        ),
        (
            "qeynos2/zone.lua",
            r#"function event_death_zone(e)
  e.self:SetVariable("zone", e.killed:GetEntityVariable("k") .. " " .. tostring(e.killed:HasTimer("t")))
  e.killed:ClearEntityVariables()
  e.self:SetVariable("cleared", #e.killed:GetEntityVariables() .. e.corpse:GetEntityVariable("k"))
end"#,
        ),
        (
            "global/global_player.lua",
            r#"function event_say(e)
  local c = eq.get_entity_list():GetCorpseByID(tonumber(e.message))
  eq.get_zone():SetVariable("after", tostring(c:HasTimer("t")))
end"#,
        ),
    ]);
    let n = s.entity.npcs.get_mut(&nid).unwrap();
    n.combat.add_hate(cid, 100, 50, false);
    let hit = eq_formulas::combat::DamageHitInfo::default();
    s.npc_death(nid, cid, &hit, None, None).await;
    s.quest_flush().await;
    for k in ["merit", "complete", "zone"] {
        let seen = s.quest_prox.zone_vars.get(k).map(String::as_str);
        assert_eq!(seen, Some("v true"), "{k}");
    }
    let zone = |s: &Server, k: &str| s.quest_prox.zone_vars.get(k).cloned();
    assert_eq!(zone(&s, "corpse").as_deref(), Some("false0 v0 v c 1 1"));
    assert_eq!(zone(&s, "cleared").as_deref(), Some("0c"));
    // the NPC's variables and timers end with it; the corpse keeps what was set on it
    assert!(s.entity.corpses.contains_key(&nid));
    assert_eq!(var(&s, nid, "k").as_deref(), Some("c"));
    s.quest_event_player(crate::quest::Event::Say, cid, &nid.to_string());
    s.quest_flush().await;
    assert_eq!(zone(&s, "after").as_deref(), Some("false"));
}

/// Gives the zone of `s` the NPC types 100 and 101.
fn boss_types(s: &mut Server) {
    let z = s.zone.as_mut().unwrap();
    for id in [100, 101] {
        let t = NpcType {
            npc_id: id,
            name: format!("a_boss_{id}"),
            max_hp: 100,
            current_hp: 100,
            level: 5,
            ..Default::default()
        };
        z.spawns.npctable.insert(id, Arc::new(t));
    }
}

/// A zone nobody is in, booted through `zone_init_npcs` with these files under `quests/`.
async fn boot(files: &[(&str, &str)]) -> (Server, PathBuf) {
    boot_with(files, Arc::new(crate::npc_hooks::Vanilla)).await
}

async fn boot_with(
    files: &[(&str, &str)],
    hooks: Arc<dyn crate::npc_hooks::NpcHooks>,
) -> (Server, PathBuf) {
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.skip_npc_load = true;
    s.npc_hooks = hooks;
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    boss_types(&mut s);
    s.zone.as_mut().unwrap().zone_time = crate::eqtime::EqTime::new(crate::unix_now());
    let dir = write_files(files);
    s.cfg.dir = dir.clone();
    s.cfg.quest_dir = "quests".into();
    assert!(s.zone_init_npcs().await);
    (s, dir)
}

fn of_type(s: &Server, npc_type: u32) -> Vec<u16> {
    let npcs = s.entity.npcs.values();
    npcs.filter(|n| n.npc_type.npc_id == npc_type)
        .map(|n| n.id)
        .collect()
}

const BOSS_ENCOUNTER: &str = "function event_encounter_load(e)
  local n = eq.spawn2(101, 0, 0, 1, 2, 3, 4)
  n:SetEntityVariable('id', tostring(n:GetID()))
end";

/// What script_init and the encounter it loads spawn is there when the boot is done: no later event is needed, the
/// returned NPC takes calls and a script error does not stop the zone. The C++ adds the NPC inside the call
/// (questmgr.cpp:204); here the script gets its reserved id and the zone makes it in the flush after the load.
/// Before, `eq.spawn2` returned nil there and the rest waited for the zone's first event.
#[tokio::test(flavor = "current_thread")]
async fn init_scripts_spawn_at_boot() {
    let (mut s, dir) = boot(&[
        (
            "quests/qeynos2/script_init.lua",
            "local n = eq.spawn2(100, 0, 0, 1, 2, 3, 4)
             n:SetEntityVariable('id', tostring(n:GetID()))
             n:SetHP(7)
             n:SetEntityVariable('hour', tostring(eq.get_zone_time().zone_hour))
             eq.spawn2(999, 0, 0, 1, 2, 3, 4)
             eq.load_encounter('boss')
             n:SetEntityVariable('both', tostring(eq.get_entity_list():IsMobSpawnedByNpcTypeID(101)))
             error('boom')",
        ),
        ("quests/qeynos2/encounters/boss.lua", BOSS_ENCOUNTER),
        (
            "quests/global/global_npc.lua",
            "function event_spawn(e) e.self:SetEntityVariable('spawned', 'yes') end",
        ),
    ])
    .await;
    let (first, second) = (of_type(&s, 100), of_type(&s, 101));
    assert_eq!((first.len(), second.len()), (1, 1));
    for n in [first[0], second[0]] {
        assert_eq!(var(&s, n, "id"), Some(n.to_string()));
        assert_eq!(var(&s, n, "spawned").as_deref(), Some("yes"));
    }
    assert_eq!(var(&s, first[0], "both").as_deref(), Some("true"));
    // the zone's clock (9:00 is hour 8 to a script), and no id is left taken by the type that does not exist
    assert_eq!(var(&s, first[0], "hour").as_deref(), Some("8"));
    assert!(s.entity.reserved.lock().unwrap().is_empty());
    assert_eq!(s.entity.npcs.get(&first[0]).unwrap().current_hp, 7);
    // the scripts still run after the error
    let later = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
    assert_eq!(var(&s, later, "spawned").as_deref(), Some("yes"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Records how many NPCs the zone held when the hook before its spawns ran.
#[derive(Default)]
struct NpcsAtHook(std::sync::Mutex<Vec<usize>>);

impl crate::npc_hooks::NpcHooks for NpcsAtHook {
    fn before_populate<'a>(&'a self, s: &'a mut Server) -> crate::npc_hooks::HookFuture<'a> {
        self.0.lock().unwrap().push(s.entity.npcs.len());
        Box::pin(async {})
    }
}

/// A script spawns as it loads at boot: the hook "before any NPC spawns" has run by then, and once.
#[tokio::test(flavor = "current_thread")]
async fn the_hook_before_the_spawns_runs_before_a_script_spawns_at_boot() {
    let seen = Arc::new(NpcsAtHook::default());
    let (s, dir) = boot_with(
        &[(
            "quests/qeynos2/script_init.lua",
            "eq.spawn2(100, 0, 0, 1, 2, 3, 4)",
        )],
        seen.clone(),
    )
    .await;
    assert_eq!(of_type(&s, 100).len(), 1);
    assert_eq!(*seen.0.lock().unwrap(), [0]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `#reload quests` runs script_init again (lua_parser.cpp:1062): `spawn2` makes a second NPC and `unique_spawn` does
/// not, as in the C++, and the areas of before are gone (worldserver.cpp:4643).
#[tokio::test(flavor = "current_thread")]
async fn a_reload_spawns_what_the_cpp_spawns() {
    let (mut s, dir) = boot(&[(
        "quests/global/script_init.lua",
        "eq.spawn2(100, 0, 0, 1, 2, 3, 4) eq.unique_spawn(101, 0, 0, 1, 2, 3, 4)",
    )])
    .await;
    assert_eq!((of_type(&s, 100).len(), of_type(&s, 101).len()), (1, 1));
    s.quest_add_area(99, 0, [0.0; 6]);
    s.server_reload(crate::hot_reload::kind::QUESTS, None).await;
    assert_eq!((of_type(&s, 100).len(), of_type(&s, 101).len()), (2, 1));
    assert!(s.quest_prox.areas.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same encounter loaded by `eq.load_encounter` in an event.
#[tokio::test(flavor = "current_thread")]
async fn an_encounter_loaded_in_an_event_spawns() {
    let (mut s, cid, nid, dir) = world(&[
        (
            "global/global_npc.lua",
            "function event_say(e) eq.load_encounter('boss') end",
        ),
        ("qeynos2/encounters/boss.lua", BOSS_ENCOUNTER),
    ]);
    boss_types(&mut s);
    s.entity.clients.get_mut(&cid).unwrap().combat.target = Some(nid);
    s.quest_say(cid, b"hail", 3);
    s.quest_flush().await;
    let made = of_type(&s, 101);
    assert_eq!(made.len(), 1);
    assert_eq!(var(&s, made[0], "id"), Some(made[0].to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}
