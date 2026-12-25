//! The entities a quest event is sent with: only the ones it names; the script thread fetches the
//! rest of the zone when a script looks further. Tests of that, and a timing of the event path in
//! a populated zone (ignored, run by hand):
//! `cargo test --release -p rust-zone quest_bench -- --ignored --nocapture`
use std::collections::HashMap;
use std::sync::Arc;

use eq_quest_lua::{EntRef, Event};

use crate::client::{Client, ClientState, ConnState};
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::quest::Quests;
use crate::{Server, itest};

const NPCS: u16 = 400;
const CLIENTS: u16 = 24;

/// A zone with `NPCS` NPCs (the first has a script) and `CLIENTS` clients.
fn populated(script: &str) -> (Server, u16, u16) {
    populated_with(script, NPCS, CLIENTS)
}

/// A zone with `npcs` NPCs (entity ids from 1000; the first, type 100 "Bench_Tester", has the
/// script, the others are type 101) and `clients` clients "Bench0".. (the first one's id is returned).
fn populated_with(script: &str, npcs: u16, clients: u16) -> (Server, u16, u16) {
    populated_with_zone(script, "", npcs, clients)
}

/// [`populated_with`] and a zone script (`zone.lua`) when `zone_script` is not empty.
fn populated_with_zone(
    script: &str,
    zone_script: &str,
    npcs: u16,
    clients: u16,
) -> (Server, u16, u16) {
    let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
    let mut first = 0;
    for i in 0..clients {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = format!("Bench{i}").into_bytes();
        c.level = 50;
        let id = s.entity.add_client(c);
        if i == 0 {
            first = id;
        }
    }
    let scripted = Arc::new(NpcType {
        npc_id: 100,
        name: "Bench_Tester".into(),
        max_hp: 100,
        current_hp: 100,
        level: 5,
        ..Default::default()
    });
    let plain = Arc::new(NpcType {
        npc_id: 101,
        name: "a_bench_rat".into(),
        max_hp: 100,
        current_hp: 100,
        level: 5,
        ..Default::default()
    });
    for i in 0..npcs {
        let t = if i == 0 {
            scripted.clone()
        } else {
            plain.clone()
        };
        let mut npc = Npc::new(t, 0, [f32::from(i), 0.0, 0.0, 0.0], None);
        npc.id = 1000 + i;
        s.entity.npcs.insert(npc.id, npc);
    }
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("zz_qbench_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("testzone")).unwrap();
    std::fs::write(dir.join("testzone").join("Bench_Tester.lua"), script).unwrap();
    if !zone_script.is_empty() {
        std::fs::write(dir.join("testzone").join("zone.lua"), zone_script).unwrap();
    }
    s.quests = Some(Quests::start(
        vec![dir],
        vec![],
        "testzone",
        0,
        vec![],
        HashMap::new(),
        (1, 0, "Test".into()),
        None,
    ));
    (s, first, 1000)
}

/// What the client was sent since the last call, as text.
fn said(s: &mut Server, id: u16) -> String {
    let c = s.entity.clients.get_mut(&id).unwrap();
    std::mem::take(&mut c.outbox)
        .iter()
        .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
        .collect::<Vec<_>>()
        .join("|")
}

fn per_call(label: &str, n: u32, mut f: impl FnMut()) {
    let t = eq_clock::real::now();
    for _ in 0..n {
        f();
    }
    let us = t.elapsed().as_secs_f64() * 1e6 / f64::from(n);
    println!("{label:<52} {us:>9.1} us/call");
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "timing, run by hand"]
async fn quest_bench_event_cost_in_a_populated_zone() {
    let (mut s, cid, nid) = populated(
        r#"function event_say(e)
  if e.message:find("hail") then e.other:Message(15, "Hello, " .. e.other:GetName() .. ".") end
  if e.message:find("count") then
    local n = 0
    for m in eq.get_entity_list():GetNPCList().entries do n = n + 1 end
    e.other:Message(15, "npcs " .. n)
  end
  if e.message:find("timer") then eq.set_timer("far", 3600000) end
end
function event_timer(e) end"#,
    );
    let init = Some(EntRef::client(u32::from(cid)));
    println!("{NPCS} NPCs, {CLIENTS} clients");
    // the script runs: the hail is answered, the count is the NPC list
    s.quest_event_npc(Event::Say, nid, init, "hail", 0, &[]);
    s.quest_event_npc(Event::Say, nid, init, "count", 0, &[]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(text.contains("Hello, Bench0."), "{text}");
    assert!(text.contains(&format!("npcs {NPCS}")), "{text}");
    per_call("say to a scripted NPC (self and other only)", 2000, || {
        s.quest_event_npc(Event::Say, nid, init, "hail", 0, &[]);
    });
    per_call("say, the script walks the NPC list", 500, || {
        s.quest_event_npc(Event::Say, nid, init, "count", 0, &[]);
    });
    per_call("event for an NPC without a script", 2000, || {
        s.quest_event_npc(Event::Combat, nid + 1, init, "1", 0, &[]);
    });
    per_call("event_say of a client (no player script)", 2000, || {
        s.quest_event_player(Event::Say, cid, "hail");
    });
    s.quest_event_npc(Event::Say, nid, init, "timer", 0, &[]);
    s.quest_flush().await;
    assert!(s.quests.as_ref().unwrap().has_timers());
    let t = eq_clock::real::now();
    for _ in 0..2000 {
        s.quest_process().await;
    }
    println!(
        "{:<52} {:>9.1} us/call",
        "quest_process with one timer that is not due",
        t.elapsed().as_secs_f64() * 1e6 / 2000.0
    );
    for c in s.entity.clients.values_mut() {
        c.outbox.clear();
    }
}

/// An event goes out with the entities it names; a script that looks at another mob, or at the
/// entity lists, still sees the whole zone, read while the zone waits for the event.
#[tokio::test(flavor = "current_thread")]
async fn a_script_sees_the_mobs_its_event_did_not_name() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_say(e)
  local list = eq.get_entity_list()
  local other = list:GetMob(tonumber(e.message))
  local npcs, clients = 0, 0
  for _ in list:GetNPCList().entries do npcs = npcs + 1 end
  for _ in list:GetClientList().entries do clients = clients + 1 end
  e.other:Message(15, e.self:GetName() .. " sees " .. other:GetName() .. " hp " .. other:GetHP()
    .. " of " .. npcs .. " npcs and " .. clients .. " clients")
end
function event_spawn(e)
  local n = 0
  for _ in eq.get_entity_list():GetNPCList().entries do n = n + 1 end
  for c in eq.get_entity_list():GetClientList().entries do c:Message(15, "spawn saw " .. n) end
end"#,
        5,
        3,
    );
    s.entity.npcs.get_mut(&1003).unwrap().current_hp = 77;
    let init = Some(EntRef::client(u32::from(cid)));
    s.quest_event_npc(Event::Say, nid, init, "1003", 0, &[]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(
        text.contains("Bench_Tester sees a_bench_rat hp 77 of 5 npcs and 3 clients"),
        "{text}"
    );
    // the same from a spawn event (it used to be sent with the spawned NPC alone)
    assert!(s.snap_begin().is_empty());
    s.quest_event_npc(Event::Spawn, nid, None, "", 0, &[]);
    // a mob that left the zone's lists is still the event's own NPC, as it was sent, but not in `npc_list` (a dying NPC)
    let ty = s.entity.npcs.get(&nid).unwrap().npc_type.clone();
    let mut gone = Npc::new(ty, 0, [0.0; 4], None);
    gone.id = 1999;
    gone.current_hp = 5;
    s.quest_event_npc_with(Event::Say, 1999, Some((&gone, true)), init, "1999", 0, &[]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(text.contains("spawn saw 5"), "{text}");
    assert!(
        text.contains("Bench_Tester sees Bench_Tester hp 5 of 5 npcs and 3 clients"),
        "{text}"
    );
}

/// A dying NPC's corpse has its entity id. The death script's `self` is the NPC, as the event
/// sent it, and stays the NPC once the script has made the zone send the rest of its entities
/// (the corpse among them).
#[tokio::test(flavor = "current_thread")]
async fn a_dying_npc_is_itself_and_not_its_corpse() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_death_complete(e)
  local function who() return e.self:GetName() .. " npc " .. tostring(e.self:IsNPC()) .. " hp " .. e.self:GetHP() end
  local before = who()
  local npcs = 0
  for _ in eq.get_entity_list():GetNPCList().entries do npcs = npcs + 1 end
  for c in eq.get_entity_list():GetClientList().entries do
    c:Message(15, "died: " .. before .. " / " .. who() .. " with " .. npcs .. " npcs left")
  end
end"#,
        3,
        1,
    );
    // as at a death: out of the NPC list, its corpse in the zone under the same id
    let dying = s.entity.npcs.remove(&nid).unwrap();
    s.entity.corpses.insert(
        nid,
        crate::death::Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(10, 0),
            player: None,
        },
    );
    let hit = eq_formulas::combat::DamageHitInfo::default();
    s.quest_npc_death_complete(&dying, Some(cid), Some(cid), &hit, Some(nid), None);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(
        text.contains(
            "died: Bench_Tester npc true hp 100 / Bench_Tester npc true hp 100 with 2 npcs left"
        ),
        "{text}"
    );
}

/// A pet's kill: `e.other` of the death events is `killer_mob->GetOwnerOrSelf()`, the owner (attack.cpp:2480), and
/// `e.killer_id` stays the pet's. It is taken before anything dies: a pet its script kills (`Kill()`, the killer is the
/// pet itself, gone by EVENT_DEATH_COMPLETE) has its owner there too.
#[tokio::test(flavor = "current_thread")]
async fn a_pets_kill_is_its_owners_in_the_death_events() {
    for own in [false, true] {
        let (mut s, cid, nid) = populated_with(
            r#"local function who(e) return tostring(e.other:IsClient()) .. " by " .. e.killer_id end
local early
function event_death(e) early = who(e) end
function event_death_complete(e)
  for c in eq.get_entity_list():GetClientList().entries do c:Message(15, "death " .. early .. ", complete " .. who(e)) end
end"#,
            3,
            1,
        );
        let other = *s.entity.npcs.keys().find(|&&id| id != nid).unwrap();
        let pet = if own { nid } else { other };
        s.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
            cid,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        let hit = eq_formulas::combat::DamageHitInfo::default();
        s.npc_death(nid, pet, &hit, None, None).await;
        s.quest_flush().await;
        let text = said(&mut s, cid);
        assert!(
            text.contains(&format!("death true by {pet}, complete true by {pet}")),
            "own {own}: {text}"
        );
    }
}

/// Say, Emote and Shout of a dying NPC's `event_death_complete` carry its name and text: the C++ sends them while the mob
/// is there; here they are applied after it left the NPC list, where the shout had neither name nor text (a Warder of
/// Sleeper's Tomb) and the say and emote were dropped.
#[tokio::test(flavor = "current_thread")]
async fn a_dying_npc_speaks_with_its_name() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_death_complete(e) e.self:Say("said") e.self:Emote("emoted") e.self:Shout("shouted") end"#,
        1,
        1,
    );
    let dying = s.entity.npcs.remove(&nid).unwrap();
    let hit = eq_formulas::combat::DamageHitInfo::default();
    s.quest_npc_death_complete(&dying, Some(cid), Some(cid), &hit, None, None);
    s.quest_flush().await;
    let lines: Vec<(u32, String)> = s.entity.clients[&cid]
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage)
        .map(|(_, d)| {
            let id = u32::from_le_bytes(d[4..8].try_into().unwrap());
            (id, String::from_utf8_lossy(&d[12..]).replace('\0', "|"))
        })
        .collect();
    let line = |id, text: &str| (id, format!("Bench Tester|{text}||"));
    assert_eq!(
        lines,
        [
            line(1032, "said"),
            line(1036, "emoted"),
            line(1034, "shouted")
        ]
    );
}

/// The C++ zeroes a dying NPC's id before its death events, and `IsMobSpawnedByNpcTypeID` / `CountSpawnedNPCs` skip an NPC
/// whose id is 0: a script that spawns the next stage when the last of its type is dead (the Plane of Air stormriders) sees none.
#[tokio::test(flavor = "current_thread")]
async fn a_dying_npc_is_not_counted_as_spawned() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_death_complete(e)
  local list = eq.get_entity_list()
  for c in list:GetClientList().entries do
    c:Message(15, "own " .. tostring(list:IsMobSpawnedByNpcTypeID(100)) .. " other " .. tostring(list:IsMobSpawnedByNpcTypeID(101))
      .. " count " .. eq.count_spawned_npcs({100, 101}))
  end
end"#,
        2,
        1,
    );
    let dying = s.entity.npcs.remove(&nid).unwrap();
    s.entity.corpses.insert(
        nid,
        crate::death::Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(10, 0),
            player: None,
        },
    );
    let hit = eq_formulas::combat::DamageHitInfo::default();
    s.quest_npc_death_complete(&dying, Some(cid), Some(cid), &hit, Some(nid), None);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(text.contains("own false other true count 1"), "{text}");
}

/// Only the corpse branch of the C++ death code removes the NPC from the NPC list and zeroes its id: a pet, a swarm pet, a
/// merchant or an NPC killed by an NPC (no corpse) is still spawned in its death events. Its hate list is wiped either way.
#[tokio::test(flavor = "current_thread")]
async fn a_dying_npc_without_a_corpse_is_still_spawned_and_unengaged() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_death_complete(e)
  local list = eq.get_entity_list()
  for c in list:GetClientList().entries do
    c:Message(15, "own " .. tostring(list:IsMobSpawnedByNpcTypeID(100)) .. " count " .. eq.count_spawned_npcs({100, 101})
      .. " engaged " .. tostring(e.self:IsEngaged()))
  end
end"#,
        2,
        1,
    );
    let dying = s.entity.npcs.remove(&nid).unwrap();
    let hit = eq_formulas::combat::DamageHitInfo::default();
    s.quest_npc_death_complete(&dying, Some(cid), Some(cid), &hit, None, None);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(text.contains("own true count 2 engaged false"), "{text}");
}

/// `WipeHateList()` runs before every death event but EVENT_DEATH (the hate list is intact there): in KILLED_MERIT,
/// DEATH_COMPLETE and the zone's DEATH_ZONE the dying NPC has no hate entries and is not engaged, corpse or not.
#[tokio::test(flavor = "current_thread")]
async fn the_hate_list_is_wiped_in_the_death_events() {
    for corpse in [true, false] {
        let say = r#"
local function report(tag, e)
  for c in eq.get_entity_list():GetClientList().entries do
    c:Message(15, tag .. " hate " .. #e.self:GetHateList().entries .. " engaged " .. tostring(e.self:IsEngaged()))
  end
end
function event_killed_merit(e) report("MERIT", e) end
function event_death_complete(e) report("COMPLETE", e) end"#;
        let zone = r#"
function event_death_zone(e)
  for c in eq.get_entity_list():GetClientList().entries do
    c:Message(15, "ZONE hate " .. #e.killed:GetHateList().entries .. " engaged " .. tostring(e.killed:IsEngaged()))
  end
end"#;
        let (mut s, cid, nid) = populated_with_zone(say, zone, 2, 1);
        let mut dying = s.entity.npcs.remove(&nid).unwrap();
        dying.combat.add_hate(cid, 100, 50, false);
        assert!(!dying.combat.hate.is_empty());
        let (cor, hit) = (
            corpse.then_some(nid),
            eq_formulas::combat::DamageHitInfo::default(),
        );
        if corpse {
            s.entity.corpses.insert(
                nid,
                crate::death::Corpse {
                    position: [0.0; 4],
                    spawn: crate::pod::zeroed(),
                    decay: crate::timer::Timer::new(600_000),
                    loot: crate::corpse::CorpseLoot::empty(10, 0),
                    player: None,
                },
            );
        }
        s.quest_npc_killed_merit(&dying, cid, corpse);
        s.quest_npc_death_complete(&dying, Some(cid), Some(cid), &hit, cor, None);
        s.quest_flush().await;
        let text = said(&mut s, cid);
        for tag in ["MERIT", "COMPLETE", "ZONE"] {
            assert!(
                text.contains(&format!("{tag} hate 0 engaged false")),
                "{tag} (corpse {corpse}): {text}"
            );
        }
    }
}

/// QuestManager::Process: the zone asks the script thread only once a timer is due.
#[tokio::test(flavor = "current_thread")]
async fn the_timer_pass_waits_for_a_due_timer() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_say(e) eq.set_timer("soon", 60) end
function event_timer(e)
  eq.stop_timer(e.timer)
  for c in eq.get_entity_list():GetClientList().entries do
    c:Message(15, "timer " .. e.timer .. " on " .. e.self:GetName())
  end
end"#,
        2,
        1,
    );
    assert!(!s.quests.as_ref().unwrap().timer_due());
    s.quest_event_npc(
        Event::Say,
        nid,
        Some(EntRef::client(u32::from(cid))),
        "x",
        0,
        &[],
    );
    assert!(s.quests.as_ref().unwrap().has_timers());
    assert!(!s.quests.as_ref().unwrap().timer_due());
    s.quest_process().await;
    assert_eq!(said(&mut s, cid), "");
    eq_clock::real::thread_sleep(std::time::Duration::from_millis(80));
    assert!(s.quests.as_ref().unwrap().timer_due());
    s.quest_process().await;
    let text = said(&mut s, cid);
    assert!(text.contains("timer soon on Bench_Tester"), "{text}");
    // the script stopped it: nothing is due anymore
    assert!(!s.quests.as_ref().unwrap().has_timers());
    assert!(!s.quests.as_ref().unwrap().timer_due());
}

/// Timing of the zone loop pass (`Server::process`) with idle NPCs and clients standing among them.
/// `cargo test --release -p rust-zone tick_bench -- --ignored --nocapture`
#[tokio::test(flavor = "current_thread")]
#[ignore = "timing, run by hand"]
async fn tick_bench_idle_zone() {
    let (mut s, _, _) = populated("function event_say(e) end");
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    for (i, c) in s.entity.clients.values_mut().enumerate() {
        c.position = [i as f32 * 15.0, 5.0, 0.0, 0.0];
    }
    for n in s.entity.npcs.values_mut() {
        n.spawned = true;
    }
    let ticks = 3000;
    let t = eq_clock::real::now();
    for _ in 0..ticks {
        s.process().await;
    }
    println!(
        "{NPCS} NPCs, {CLIENTS} clients: {:.1} us/tick",
        t.elapsed().as_secs_f64() * 1e6 / f64::from(ticks)
    );
}

/// Sizes of the futures the zone loop makes on every pass (each `Box::pin(fut)` copies that many bytes).
#[tokio::test(flavor = "current_thread")]
#[ignore = "diagnostic, run by hand"]
async fn tick_bench_future_sizes() {
    let (mut s, cid, nid) = populated_with("function event_say(e) end", 2, 1);
    macro_rules! size {
        ($($name:literal: $e:expr;)*) => {$(
            println!("{:>9} bytes  {}", std::mem::size_of_val(&$e), $name);
        )*};
    }
    println!(
        "{:>9} bytes  eq_formulas Mob ({} of them its three StatBonuses)",
        size_of::<eq_formulas::mob::Mob>(),
        3 * size_of::<eq_formulas::mob::StatBonuses>()
    );
    size! {
        "process": s.process();
        "process_client_spells": s.process_client_spells();
        "process_bard_songs": s.process_bard_songs();
        "process_npc_spells": s.process_npc_spells();
        "process_clients": s.process_clients();
        "client_process": s.client_process(cid);
        "client_destroy": s.client_destroy(cid);
        "client_melee_tick": s.client_melee_tick(cid);
        "auto_fire_tick": s.auto_fire_tick(cid);
        "npc_process_all": s.npc_process_all();
        "npc_melee_tick": s.npc_melee_tick(nid);
        "process_spell_ticks": s.process_spell_ticks();
        "process_npc_tick_events": s.process_npc_tick_events();
        "process_corpses": s.process_corpses();
        "barter_expire_escrow": s.barter_expire_escrow();
        "quest_process": s.quest_process();
        "quest_flush": s.quest_flush();
        "zone_process": s.zone_process();
    }
}

/// Aggro:CriticallyWoundedAggroMod: an NPC turns to the client under 20% health when the doubled
/// hate passes the other's, and every NPC of the scan sees the same health (it is worked out once
/// a scan).
#[tokio::test(flavor = "current_thread")]
async fn npcs_turn_to_the_client_that_is_nearly_dead() {
    let (mut s, _, _) = populated_with("function event_say(e) end", 2, 2);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    let clients: Vec<u16> = s.entity.clients.keys().copied().collect();
    let (strong, weak) = (clients[0], clients[1]);
    for c in s.entity.clients.values_mut() {
        c.position = [0.0, 5.0, 0.0, 0.0];
        c.calc_bonuses(&s.combat_data, &s.rules);
        c.mob.current_hp = c.max_hp;
    }
    let max = s.entity.clients[&weak].max_hp;
    assert!(max > 100, "{max}");
    let npcs: Vec<u16> = s.entity.npcs.keys().copied().collect();
    for &id in &npcs {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.spawned = true;
        // a mobile NPC (a run speed of 0 roots it for good: it takes the closest hater)
        n.perma_rooted = false;
        n.position = [2.0, 5.0, 0.0, 0.0];
        s.npc_add_to_hate_list(id, strong, 1000, false);
        s.npc_add_to_hate_list(id, weak, 600, false);
    }
    let targets = |s: &mut Server| -> Vec<Option<u16>> {
        s.scan_npc_aggro();
        s.entity.npcs.values().map(|n| n.combat.target).collect()
    };
    // both healthy: the higher hate wins
    assert_eq!(targets(&mut s), vec![Some(strong); 2]);
    // 600 doubled passes 1000
    s.entity.clients.get_mut(&weak).unwrap().mob.current_hp = max / 10;
    assert_eq!(targets(&mut s), vec![Some(weak); 2]);
    // at a quarter of its health it is not critically wounded
    s.entity.clients.get_mut(&weak).unwrap().mob.current_hp = max / 4;
    assert_eq!(targets(&mut s), vec![Some(strong); 2]);
}

/// SE 444 ImprovedTaunt: an NPC under the buff locks on the caster whatever the hate says, scales everyone
/// else's hate by the aggro modifier (limit value), and a caster that is gone fades the buff.
#[tokio::test(flavor = "current_thread")]
async fn improved_taunt_locks_the_npc_on_the_caster() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    let (mut s, _, _) = populated_with("function event_say(e) end", 1, 2);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    let clients: Vec<u16> = s.entity.clients.keys().copied().collect();
    let (strong, taunter) = (clients[0], clients[1]);
    for c in s.entity.clients.values_mut() {
        c.position = [0.0, 5.0, 0.0, 0.0];
        c.calc_bonuses(&s.combat_data, &s.rules);
        c.mob.current_hp = c.max_hp;
    }
    let npc = *s.entity.npcs.keys().next().unwrap();
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.spawned = true;
    n.perma_rooted = false;
    n.position = [2.0, 5.0, 0.0, 0.0];
    n.level = 10;
    s.npc_add_to_hate_list(npc, strong, 1000, false);
    s.npc_add_to_hate_list(npc, taunter, 10, false);
    // effect value = max level 20, limit value = 50 % for the others
    let mut sp = crate::spell_effects::tests::spell(960, 444, 20, 100, true);
    sp.limit_value[0] = 50;
    s.spells.insert_for_test(sp);
    let row = CharacterBuffs {
        spell_id: 960,
        caster_level: 30,
        ticsremaining: 50,
        ..Default::default()
    };
    let b = s.buffs_mut(npc).unwrap();
    b.slots.resize_with(4, || None);
    b.slots[1] = Some(Buff {
        row,
        caster: taunter,
    });
    s.recalculate_buffs(npc);
    assert_eq!(
        s.entity.npcs[&npc].buffs.stats.more.improved_taunt,
        [20, 50, 1]
    );
    s.scan_npc_aggro();
    assert_eq!(s.entity.npcs[&npc].combat.target, Some(taunter));
    // everybody but the caster gets half the hate
    let n = s.entity.npcs.get(&npc).unwrap();
    assert_eq!(crate::npc::improved_taunt_hate(n, strong, 100), 50);
    assert_eq!(crate::npc::improved_taunt_hate(n, taunter, 100), 100);
    // above the max level nothing applies
    s.entity.npcs.get_mut(&npc).unwrap().level = 21;
    assert_eq!(
        crate::npc::improved_taunt_hate(&s.entity.npcs[&npc], strong, 100),
        100
    );
    s.entity.npcs.get_mut(&npc).unwrap().level = 10;
    // the caster leaves: the buff fades and the hate top is back
    s.entity.clients.remove(&taunter);
    s.scan_npc_aggro();
    assert!(s.entity.npcs[&npc].buffs.slots[1].is_none());
    assert_eq!(s.entity.npcs[&npc].combat.target, Some(strong));
}

/// With no client in the zone an NPC still takes its target from the NPCs: one it hates, or the pet whose
/// ImprovedTaunt is on it.
#[tokio::test(flavor = "current_thread")]
async fn an_npc_fights_npcs_in_a_zone_without_clients() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    let (mut s, _, _) = populated_with("function event_say(e) end", 2, 0);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    let (npc, pet) = (1000, 1001);
    for n in s.entity.npcs.values_mut() {
        n.spawned = true;
        n.perma_rooted = false;
        n.level = 10;
    }
    s.npc_add_to_hate_list(npc, pet, 10, false);
    s.scan_npc_aggro();
    assert_eq!(s.entity.npcs[&npc].combat.target, Some(pet), "hated");

    // the taunt alone, nothing hated by anybody
    s.entity.npcs.get_mut(&npc).unwrap().combat = Default::default();
    s.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
        999,
        b"Owner".to_vec(),
        crate::pets::pet_type::NORMAL,
        1,
        0,
    ));
    let mut sp = crate::spell_effects::tests::spell(960, 444, 20, 100, true);
    sp.limit_value[0] = 50;
    s.spells.insert_for_test(sp);
    let row = CharacterBuffs {
        spell_id: 960,
        caster_level: 30,
        ticsremaining: 50,
        ..Default::default()
    };
    let b = s.buffs_mut(npc).unwrap();
    b.slots.resize_with(4, || None);
    b.slots[1] = Some(Buff { row, caster: pet });
    s.recalculate_buffs(npc);
    s.scan_npc_aggro();
    assert_eq!(s.entity.npcs[&npc].combat.target, Some(pet), "taunted");
    assert!(s.entity.npcs[&npc].buffs.slots[1].is_some());
}

/// `Mob::AI_Process`: a rooted NPC fights the closest entity of its hate list whatever the hate, unless it has
/// `SpecialAbility::IgnoreRootAggroRules` (42); a blind one does too.
#[tokio::test(flavor = "current_thread")]
async fn a_rooted_or_blind_npc_fights_the_closest_hater() {
    let (mut s, _, _) = populated_with("function event_say(e) end", 1, 2);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    let clients: Vec<u16> = s.entity.clients.keys().copied().collect();
    let (far, near) = (clients[0], clients[1]);
    for c in s.entity.clients.values_mut() {
        c.calc_bonuses(&s.combat_data, &s.rules);
        c.mob.current_hp = c.max_hp;
    }
    s.entity.clients.get_mut(&far).unwrap().position = [60.0, 5.0, 0.0, 0.0];
    // z is not counted: this one is the closest on the ground
    s.entity.clients.get_mut(&near).unwrap().position = [4.0, 5.0, 30.0, 0.0];
    let npc = *s.entity.npcs.keys().next().unwrap();
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.spawned = true;
    // a mobile NPC: a run speed of 0 roots for good (below)
    n.perma_rooted = false;
    n.position = [2.0, 5.0, 0.0, 0.0];
    s.npc_add_to_hate_list(npc, far, 1000, false);
    s.npc_add_to_hate_list(npc, near, 10, false);
    let target = |s: &mut Server, rooted: bool, blind: bool, ignores: i32| {
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.buffs.rooted = rooted;
        n.mob.buffs.stats.more.is_blind = blind;
        n.ai.special[42] = ignores;
        s.scan_npc_aggro();
        s.entity.npcs[&npc].combat.target
    };
    assert_eq!(target(&mut s, false, false, 0), Some(far), "the hate top");
    assert_eq!(target(&mut s, true, false, 0), Some(near), "rooted");
    assert_eq!(target(&mut s, true, false, 1), Some(far), "ability 42");
    assert_eq!(target(&mut s, false, true, 1), Some(near), "blind");
    // the closest one is gone: the other
    s.entity.clients.get_mut(&near).unwrap().combat.dead = true;
    assert_eq!(target(&mut s, true, false, 0), Some(far));
}

/// `Mob::Mob` (mob.cpp:439) sets `permarooted = (runspeed > 0) ? false : true` and `IsRooted()` is `rooted || permarooted`
/// (mob.h:1227): an NPC type with a run speed of 0 fights the closest entity of its hate list (`Mob::AI_Process`,
/// mob_ai.cpp:1062) whatever the hate, with no spell on it, and that is what two players at one spot see of a stationary
/// NPC (the combat statistics: the NPC went to whoever stood a hair closer, and the Rust zone kept the first hater).
#[tokio::test(flavor = "current_thread")]
async fn an_npc_without_a_run_speed_is_rooted_for_good() {
    let (mut s, _, _) = populated_with("function event_say(e) end", 1, 2);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    let clients: Vec<u16> = s.entity.clients.keys().copied().collect();
    let (far, near) = (clients[0], clients[1]);
    for c in s.entity.clients.values_mut() {
        c.calc_bonuses(&s.combat_data, &s.rules);
        c.mob.current_hp = c.max_hp;
    }
    s.entity.clients.get_mut(&far).unwrap().position = [60.0, 5.0, 0.0, 0.0];
    s.entity.clients.get_mut(&near).unwrap().position = [4.0, 5.0, 0.0, 0.0];
    let npc = *s.entity.npcs.keys().next().unwrap();
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.spawned = true;
    n.position = [2.0, 5.0, 0.0, 0.0];
    s.npc_add_to_hate_list(npc, far, 1000, false);
    s.npc_add_to_hate_list(npc, near, 10, false);
    let target = |s: &mut Server, speed_0: bool| {
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.perma_rooted = speed_0;
        assert!(!n.buffs.rooted, "no root spell on it");
        assert_eq!(n.is_rooted(), speed_0);
        s.scan_npc_aggro();
        s.entity.npcs[&npc].combat.target
    };
    assert_eq!(target(&mut s, false), Some(far), "mobile: the hate top");
    assert_eq!(target(&mut s, true), Some(near), "run speed 0: the closest");
    // the flag is set from the type when the NPC is made, and a client has none
    for (speed, rooted) in [(0.0, true), (1.25, false)] {
        let t = crate::npc_types::NpcType {
            runspeed: speed,
            ..Default::default()
        };
        let n = crate::npc::Npc::new(std::sync::Arc::new(t), 0, [0.0; 4], None);
        assert_eq!(n.perma_rooted, rooted, "run speed {speed}");
    }
    assert!(!s.entity.clients[&near].is_rooted());
}

/// `HateList::GetMobWithMostHateOnList`: an NPC at the hate top (a pet) does not hold the mob while a player on
/// the list stands in the mob's melee range, unless it has `SpecialAbility::AllowedToTank` (41) or
/// `Aggro:MeleeRangeAggroMod` is 0. No NPC of the zone is a pet: an NPC on a hate list is fought all the same.
#[tokio::test(flavor = "current_thread")]
async fn a_pet_does_not_hold_the_mob_while_a_player_is_in_melee_range() {
    let (mut s, _, _) = populated_with("function event_say(e) end", 2, 1);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    let player = *s.entity.clients.keys().next().unwrap();
    let c = s.entity.clients.get_mut(&player).unwrap();
    c.calc_bonuses(&s.combat_data, &s.rules);
    c.mob.current_hp = c.max_hp;
    let (npc, pet) = (1000, 1001);
    for (id, x) in [(npc, 2.0), (pet, 3.0)] {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.spawned = true;
        n.perma_rooted = false;
        n.position = [x, 5.0, 0.0, 0.0];
    }
    s.npc_add_to_hate_list(npc, pet, 1000, false);
    s.npc_add_to_hate_list(npc, player, 10, false);
    let target = |s: &mut Server, player_x: f32, may_tank: i32| {
        s.entity.clients.get_mut(&player).unwrap().position = [player_x, 5.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&pet).unwrap().ai.special[41] = may_tank;
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = None;
        s.scan_npc_aggro();
        s.entity.npcs[&npc].combat.target
    };
    assert_eq!(target(&mut s, 300.0, 0), Some(pet), "the player is away");
    assert_eq!(target(&mut s, 4.0, 0), Some(player), "in melee range");
    assert_eq!(target(&mut s, 4.0, 1), Some(pet), "the pet may tank");
    s.rules.set("Aggro:MeleeRangeAggroMod", "0");
    assert_eq!(target(&mut s, 4.0, 0), Some(pet), "no melee range rule");
}

/// `HateList::GetMobWithMostHateOnList`: a merc at the top of the list is a client type, so a player in the mob's melee
/// range does not take the mob from it (hate_list.cpp:490).
#[tokio::test(flavor = "current_thread")]
async fn a_merc_holds_the_mob_while_a_player_is_in_melee_range() {
    let (mut s, _, _) = populated_with("function event_say(e) end", 2, 1);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    let player = *s.entity.clients.keys().next().unwrap();
    let c = s.entity.clients.get_mut(&player).unwrap();
    c.calc_bonuses(&s.combat_data, &s.rules);
    c.mob.current_hp = c.max_hp;
    let (npc, merc) = (1000, 1001);
    for (id, x) in [(npc, 2.0), (merc, 3.0)] {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.spawned = true;
        n.position = [x, 5.0, 0.0, 0.0];
    }
    s.entity.npcs.get_mut(&merc).unwrap().merc = Some(Box::default());
    s.npc_add_to_hate_list(npc, merc, 1000, false);
    s.npc_add_to_hate_list(npc, player, 10, false);
    s.entity.clients.get_mut(&player).unwrap().position = [4.0, 5.0, 0.0, 0.0];
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = None;
    s.scan_npc_aggro();
    assert_eq!(s.entity.npcs[&npc].combat.target, Some(merc));
}

/// Timing of the zone loop pass with NPCs in melee with the clients (each client fought by `PER`
/// NPCs standing on it). `cargo test --release -p rust-zone tick_bench -- --ignored --nocapture`
#[tokio::test(flavor = "current_thread")]
#[ignore = "timing, run by hand"]
async fn tick_bench_fighting_zone() {
    const PER: usize = 4;
    let (mut s, _, _) = populated("function event_say(e) end");
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    // zone.npc_max_aggro_dist: past it an NPC forgets its target
    s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 600;
    let clients: Vec<u16> = s.entity.clients.keys().copied().collect();
    // skill_caps as a live server has it: a row per class, level and skill
    for class in 1..=16u8 {
        for level in 1..=100u8 {
            for skill in 0..=eq_formulas::mob::HIGHEST_SKILL as u8 {
                let cap = u16::from(level) * 5;
                std::sync::Arc::make_mut(&mut s.combat_data)
                    .caps
                    .insert((class, level, skill), cap);
            }
        }
    }
    // an empty zone puts its NPCs to sleep and then shuts down
    s.numclients = clients.len() as _;
    // a stream per client, or the first pass takes each client for linkdead: the packets are
    // encoded and queued as for a live client
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut net = crate::net::Net::new(
        sock,
        eq_stream::Opts::default(),
        eq_rof2::OpcodeMap::parse(include_str!("../../eq-rof2/data/patch_RoF2.conf")),
    );
    let mut request = [0u8; 14];
    request[1] = eq_stream::OP_SESSION_REQUEST;
    request[10..14].copy_from_slice(&512u32.to_be_bytes());
    for (i, c) in s.entity.clients.values_mut().enumerate() {
        c.addr = format!("127.0.0.1:{}", 20000 + i).parse().unwrap();
        net.on_udp(c.addr, &request);
        net.peers.get_mut(&c.addr).unwrap().ident = crate::net::Ident::Identified;
        c.position = [i as f32 * 40.0, 5.0, 0.0, 0.0];
        c.max_hp = 2_000_000_000;
        c.mob.current_hp = 2_000_000_000;
    }
    s.net = Some(net);
    let npcs: Vec<u16> = s.entity.npcs.keys().copied().collect();
    for (i, id) in npcs.into_iter().take(clients.len() * PER).enumerate() {
        let target = clients[i / PER];
        let pos = s.entity.clients[&target].position;
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.spawned = true;
        n.position = [pos[0] + 2.0, pos[1], pos[2], 0.0];
        s.npc_add_to_hate_list(id, target, 1000, false);
    }
    for n in s.entity.npcs.values_mut() {
        n.spawned = true;
    }
    let ticks = 3000;
    let t = eq_clock::real::now();
    for tick in 0..ticks {
        // nobody acknowledges what is sent: a fresh stream now and then, or the unacknowledged
        // packets pile up and the timing is of the allocator
        if tick % 8 == 0 {
            let net = s.net.as_mut().unwrap();
            let opts = net.opts;
            for p in net.peers.values_mut() {
                p.conn =
                    eq_stream::Connection::new_server(&request, 0, eq_clock::real::now(), opts)
                        .unwrap();
            }
        }
        // the test clock: the attack timers come due as they would over 3000 x 33 ms
        crate::timer::set_for_test(crate::timer::current_time() + 33);
        s.process().await;
    }
    let engaged = s.entity.npcs.values().filter(|n| n.is_engaged()).count();
    println!(
        "{NPCS} NPCs ({engaged} fighting), {CLIENTS} clients: {:.1} us/tick",
        t.elapsed().as_secs_f64() * 1e6 / f64::from(ticks)
    );
    assert!(engaged >= clients.len() * PER / 2, "{engaged}");
}

/// [`tick_bench_fighting_zone`] with the clients swinging back and walking to and fro, so the NPCs
/// chase them and positions go out. `cargo test --release -p rust-zone tick_bench -- --ignored --nocapture`
#[tokio::test(flavor = "current_thread")]
#[ignore = "timing, run by hand"]
async fn tick_bench_busy_zone() {
    use crate::structs::emu::PlayerPositionUpdateClient_Struct;
    const PER: usize = 4;
    let (mut s, _, _) = populated("function event_say(e) end");
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    // zone.npc_max_aggro_dist: past it an NPC forgets its target
    s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 600;
    let clients: Vec<u16> = s.entity.clients.keys().copied().collect();
    // skill_caps as a live server has it: a row per class, level and skill
    for class in 1..=16u8 {
        for level in 1..=100u8 {
            for skill in 0..=eq_formulas::mob::HIGHEST_SKILL as u8 {
                let cap = u16::from(level) * 5;
                std::sync::Arc::make_mut(&mut s.combat_data)
                    .caps
                    .insert((class, level, skill), cap);
            }
        }
    }
    // an empty zone puts its NPCs to sleep and then shuts down
    s.numclients = clients.len() as _;
    // a stream per client, or the first pass takes each client for linkdead: the packets are
    // encoded and queued as for a live client
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut net = crate::net::Net::new(
        sock,
        eq_stream::Opts::default(),
        eq_rof2::OpcodeMap::parse(include_str!("../../eq-rof2/data/patch_RoF2.conf")),
    );
    let mut request = [0u8; 14];
    request[1] = eq_stream::OP_SESSION_REQUEST;
    request[10..14].copy_from_slice(&512u32.to_be_bytes());
    for (i, c) in s.entity.clients.values_mut().enumerate() {
        c.addr = format!("127.0.0.1:{}", 20000 + i).parse().unwrap();
        net.on_udp(c.addr, &request);
        net.peers.get_mut(&c.addr).unwrap().ident = crate::net::Ident::Identified;
        c.position = [i as f32 * 40.0, 5.0, 0.0, 0.0];
        c.calc_bonuses(&s.combat_data, &s.rules);
        c.max_hp = 2_000_000_000;
        c.mob.current_hp = 2_000_000_000;
    }
    s.net = Some(net);
    let npcs: Vec<u16> = s.entity.npcs.keys().copied().collect();
    for (i, id) in npcs.into_iter().take(clients.len() * PER).enumerate() {
        let target = clients[i / PER];
        let pos = s.entity.clients[&target].position;
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.spawned = true;
        n.position = [pos[0] + 2.0, pos[1], pos[2], 0.0];
        s.npc_add_to_hate_list(id, target, 1000, false);
        let n = s.entity.npcs.get_mut(&id).unwrap();
        // a mobile NPC that outlasts the run
        n.perma_rooted = false;
        n.max_hp = 2_000_000_000;
        n.current_hp = 2_000_000_000;
        let c = s.entity.clients.get_mut(&target).unwrap();
        c.combat.target = Some(id);
        c.combat.auto_attack = true;
    }
    for n in s.entity.npcs.values_mut() {
        n.spawned = true;
    }
    // NPCs move by the tick, not by how long the last pass took
    s.zone.as_mut().unwrap().spawns.fixed_frame_time = Some(0.033);
    let ticks = 3000;
    let t = eq_clock::real::now();
    for tick in 0..ticks {
        // nobody acknowledges what is sent: a fresh stream now and then, or the unacknowledged
        // packets pile up and the timing is of the allocator
        if tick % 8 == 0 {
            let net = s.net.as_mut().unwrap();
            let opts = net.opts;
            for p in net.peers.values_mut() {
                p.conn =
                    eq_stream::Connection::new_server(&request, 0, eq_clock::real::now(), opts)
                        .unwrap();
            }
        }
        // the test clock: the attack timers come due as they would over 3000 x 33 ms
        crate::timer::set_for_test(crate::timer::current_time() + 33);
        // each client sends its position five times a second: out for 3 s, back for 3 s
        if tick % 6 == 0 {
            let step = if tick % 180 < 90 { 4.0 } else { -4.0 };
            for &id in &clients {
                let mut u: PlayerPositionUpdateClient_Struct = crate::pod::zeroed();
                let p = s.entity.clients[&id].position;
                (u.spawn_id, u.x_pos, u.y_pos, u.z_pos) = (id, p[0], p[1] + step, p[2]);
                s.handle_client_update(id, &crate::pod::to_vec(&u));
            }
        }
        s.process().await;
    }
    let engaged = s.entity.npcs.values().filter(|n| n.is_engaged()).count();
    println!(
        "{NPCS} NPCs ({engaged} fighting), {CLIENTS} clients: {:.1} us/tick",
        t.elapsed().as_secs_f64() * 1e6 / f64::from(ticks)
    );
    assert!(engaged >= clients.len() * PER / 2, "{engaged}");
}

/// EVENT_LOOT_ADDED reaches the NPC's script with the item and its augments (`quest_event_loot_added`
/// is what NPC AddItem and the spawn of an NPC with loot call); an NPC without the handler costs no event.
#[tokio::test(flavor = "current_thread")]
async fn loot_added_reaches_the_npcs_script() {
    use crate::item_data::{Fut, ItemData, ItemSource};
    struct One(Arc<ItemData>);
    impl ItemSource for One {
        fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
            (id == self.0.ID).then(|| self.0.clone())
        }
        fn load<'a>(
            &'a mut self,
            _: &'a crate::db::Db,
            _: &'a crate::rules::Rules,
            _: Vec<u32>,
        ) -> Fut<'a> {
            Box::pin(async { Ok(()) })
        }
    }
    let (mut s, cid, nid) = populated_with(
        r#"function event_loot_added(e)
  for c in eq.get_entity_list():GetClientList().entries do
    c:Message(15, "loot " .. e.item_id .. " " .. e.item_name .. " x" .. e.item_charges .. " aug " .. e.augment_two)
  end
end"#,
        3,
        1,
    );
    let mut d: ItemData = eq_rof2::pod::zeroed();
    d.ID = 1001;
    for (i, b) in "Rusty Sword".bytes().enumerate() {
        d.Name[i] = b as i8;
    }
    s.items.source = Box::new(One(Arc::new(d)));
    s.quest_event_loot_added(nid, 1001, 2, [0, 77, 0, 0, 0, 0]);
    // the unscripted NPC raises nothing
    s.quest_event_loot_added(nid + 1, 1001, 2, [0; 6]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert_eq!(
        text.matches("loot 1001 Rusty Sword x2 aug 77").count(),
        1,
        "{text}"
    );
}

/// `NPC::Death` says the damage of a killing spell only once EVENT_DEATH has let the NPC die (attack.cpp:2492-2517): a script that
/// keeps it alive at 0 hp keeps the line back too.
#[tokio::test(flavor = "current_thread")]
async fn a_script_that_spares_the_npc_keeps_the_killing_spell_line_back() {
    for (script, told) in [
        ("function event_death(e) return 1 end", false),
        ("function event_death(e) end", true),
    ] {
        let (mut s, cid, nid) = populated_with(script, 2, 1);
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: 100,
            ..Default::default()
        };
        s.npc_death(nid, cid, &hit, Some(777), None).await;
        let heard = s.entity.clients[&cid].outbox.iter().any(|(op, p)| {
            *op == eq_rof2::ops::OP_FormattedMessage
                && p.len() > 8
                && u32::from_le_bytes(p[4..8].try_into().unwrap()) == 9073
        });
        assert_eq!(heard, told, "script {script:?}");
        assert_eq!(
            s.entity.npcs.contains_key(&nid),
            !told,
            "kept alive: {script:?}"
        );
    }
}

/// A mob drawn into combat gets EVENT_COMBAT with the attacker as `other`; EVENT_AGGRO, which the zone raises for a client
/// attacker (attack.cpp:3294-3300), runs no Lua (`ConvertLuaEvent`). Before, `event_aggro` ran.
#[tokio::test(flavor = "current_thread")]
async fn event_aggro_is_no_lua_event() {
    use eq_formulas::combat::DamageHitInfo;
    for (by_client, text) in [(true, "combat Bench0"), (false, "combat a_bench_rat")] {
        let (mut s, cid, nid) = populated_with(
            r#"function event_aggro(e) e.self:Say("aggro " .. e.other:GetName()) end
function event_combat(e) e.self:Say("combat " .. e.other:GetName()) end"#,
            2,
            1,
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        let source = if by_client { cid } else { nid + 1 };
        let hit = DamageHitInfo {
            damage_done: 5,
            ..Default::default()
        };
        s.deliver_hit(source, nid, hit, Some(10)).await;
        s.quest_flush().await;
        let said = said(&mut s, cid);
        let said = said
            .split('|')
            .filter_map(|m| {
                let at = m.find("aggro ").or_else(|| m.find("combat "))?;
                Some(m[at..].trim_end_matches('\0').to_string())
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(said.contains(text) && !said.contains("aggro"), "{said}");
    }
}

/// `AI_Event_Engaged` sends EVENT_COMBAT with the attacker as `other`, an NPC attacker as well (mob_ai.cpp:1781).
#[tokio::test(flavor = "current_thread")]
async fn the_engaged_event_names_an_npc_attacker() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_aggro(e) e.self:Say("aggro") end
function event_combat(e) e.self:Say("combat " .. e.other:GetName()) end"#,
        2,
        1,
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    s.entity
        .npcs
        .get_mut(&nid)
        .unwrap()
        .combat
        .hate
        .add(nid + 1, 10, 0);
    s.ai_event_engaged(nid);
    s.quest_flush().await;
    let said = said(&mut s, cid);
    assert!(
        said.contains("combat a_bench_rat") && !said.contains("aggro"),
        "{said}"
    );
}

/// The C++ changes the stat inside `ModifyNPCStat`, so a script that reads it back sees the new value: a script that raises
/// `max_hp` and heals to `GetMaxHP()` leaves a full NPC. The change keeps its place among the queued actions, and the read
/// sees it after a queued spawn too.
#[tokio::test(flavor = "current_thread")]
async fn a_stat_a_script_changes_is_read_back_in_the_same_event() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_say(e)
  local n = e.self
  local ratio = n:GetHPRatio()
  if e.message == "queued" then
    -- a queued action on this NPC ahead of the change: it still comes first
    eq.signal(999999, 1)
    n:SetHP(500)
  end
  n:ModifyNPCStat("max_hp", "400")
  if e.message == "scale" then n:SetHP(n:GetMaxHP() * ratio / 100) end
  n:ModifyNPCStat("ac", "77")
  n:ModifyNPCStat("min_hit", "11")
  n:ModifyNPCStat("max_hit", "22")
  n:ModifyNPCStat("str", "33")
  n:ModifyNPCStat("mr", "44")
  n:ModifyNPCStat("level", "9")
  e.other:Message(15, "read " .. table.concat({ n:GetMaxHP(), n:GetAC(), n:GetMinDMG(), n:GetMaxDMG(), n:GetSTR(),
    n:GetMR(), n:GetLevel(), n:GetNPCStat("max_hit") }, " "))
end"#,
        2,
        1,
    );
    for (message, hp) in [("scale", 400), ("queued", 100)] {
        let n = s.entity.npcs.get_mut(&nid).unwrap();
        n.current_hp = 100;
        n.max_hp = 100;
        s.quest_event_npc(
            Event::Say,
            nid,
            Some(EntRef::client(u32::from(cid))),
            message,
            0,
            &[],
        );
        s.quest_flush().await;
        let text = said(&mut s, cid);
        assert!(
            text.contains("read 400 77 11 22 33 44 9 22"),
            "{message}: {text}"
        );
        // "queued": SetHP(500) ran against the old maximum, before the change, as in the script
        let n = &s.entity.npcs[&nid];
        assert_eq!((n.current_hp, n.max_hp), (hp, 400), "{message}");
    }
}

/// An NPC `eq.spawn2` has only promised is not in the zone yet: its stat change waits in the queue for it.
#[tokio::test(flavor = "current_thread")]
async fn a_stat_change_on_a_promised_npc_is_not_lost() {
    let (mut s, _, nid) = populated_with(
        r#"function event_signal(e)
  eq.spawn2(300, 0, 0, 1, 2, 3, 0):ModifyNPCStat("max_hp", "999")
end"#,
        1,
        1,
    );
    let mut zone = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "testzone", 0, 0);
    let made = NpcType {
        npc_id: 300,
        name: "Made".into(),
        max_hp: 10,
        current_hp: 10,
        level: 1,
        ..Default::default()
    };
    zone.spawns.npctable.insert(300, Arc::new(made));
    s.zone = Some(zone);
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_flush().await;
    let made = s.entity.npcs.values().find(|n| n.npc_type.npc_id == 300);
    assert_eq!(made.expect("spawned").max_hp, 999);
}

/// The zone of [`populated_with`] that can make NPC type 300.
fn with_spawnable(script: &str) -> (Server, u16, u16) {
    let (mut s, cid, nid) = populated_with(script, 1, 1);
    let mut zone = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "testzone", 0, 0);
    let made = NpcType {
        npc_id: 300,
        name: "Made".into(),
        max_hp: 10,
        current_hp: 10,
        level: 1,
        ..Default::default()
    };
    zone.spawns.npctable.insert(300, Arc::new(made));
    s.zone = Some(zone);
    (s, cid, nid)
}

/// QuestManager::spawn2 has made the NPC when it returns, so a script reads the type's race, class and gender from the
/// NPC it got back. Before, they read as 0 until the event had returned.
#[tokio::test(flavor = "current_thread")]
async fn a_spawned_npc_reads_as_its_type_at_once() {
    let (mut s, cid, nid) = with_spawnable(
        r#"function event_signal(e)
  local made = eq.spawn2(301, 0, 0, 1, 2, 3, 0)
  e.self:Say("is " .. made:GetRace() .. " " .. made:GetClass() .. " " .. made:GetGender())
end"#,
    );
    let t = NpcType {
        npc_id: 301,
        name: "Typed".into(),
        max_hp: 10,
        level: 1,
        race: 42,
        class_: 3,
        gender: 2,
        ..Default::default()
    };
    let zone = s.zone.as_mut().unwrap();
    zone.spawns.npctable.insert(301, Arc::new(t));
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(text.contains("is 42 3 2"), "{text}");
}

/// QuestManager::spawn2 of a type the zone has not loaded reads its `npc_types` row as the zone reads it for the NPC
/// it then makes: a name byte that is not UTF-8 (a latin1 connection hands it on as it is; a binary column stands in
/// for one here) is read. Before, the script thread panicked on it.
#[tokio::test(flavor = "current_thread")]
async fn a_spawned_type_name_is_read_byte_for_byte() {
    use mysql_async::prelude::Queryable;
    itest::with_scratch_at(
        itest::Scratch("zz_rustzone_qn"),
        &[("npc_types", "1 LIMIT 1")],
        |db| async move {
            let mut c = db.conn().await.unwrap();
            let table = db.t("npc_types");
            c.query_drop(format!("ALTER TABLE {table} MODIFY name VARBINARY(64)"))
                .await
                .unwrap();
            c.query_drop(format!(
                "UPDATE {table} SET id = 999, name = X'5AF665', level = 3"
            ))
            .await
            .unwrap();
            let (mut s, cid, nid) = with_spawnable(
                r#"function event_signal(e)
  if e.signal == 1 then
    first = eq.spawn2(999, 0, 0, 1, 2, 3, 0):GetName()
  else
    for npc in eq.get_entity_list():GetNPCList().entries do
      if npc:GetNPCTypeID() == 999 then e.self:Say("same " .. tostring(npc:GetName():sub(1, #first) == first)) end
    end
  end
end"#,
            );
            s.quests
                .as_ref()
                .unwrap()
                .set_instance_backend(crate::quest_instances::InstanceCfg {
                    db: db.clone(),
                    rules: s.rules.clone(),
                    zones: Default::default(),
                });
            s.db = db;
            for signal in ["1", "2"] {
                s.quest_event_npc(Event::Signal, nid, None, signal, 0, &[]);
                s.quest_flush().await;
            }
            let text = said(&mut s, cid);
            assert!(text.contains("same true"), "{text}");
        },
    )
    .await;
}

/// QuestManager::spawn2 adds the NPC inside the call (`EntityList::AddNPC`): the event that spawned it finds it in
/// the entity lists, also in one it read before, and what it says to it is not lost. Before, only the calls by entity
/// id and NPC type knew of it: GetNPCList left it out and its Say went nowhere.
#[tokio::test(flavor = "current_thread")]
async fn a_spawned_npc_is_in_the_lists_of_its_event() {
    let (mut s, cid, nid) = with_spawnable(
        r#"function event_signal(e)
  local function count()
    local n = 0
    for npc in eq.get_entity_list():GetNPCList().entries do
      if npc:GetNPCTypeID() == 300 then n = n + 1 end
    end
    return n
  end
  local before = count()
  local made = eq.spawn2(300, 0, 0, 1, 2, 3, 0)
  made:Say("made says")
  e.self:Say("lists " .. before .. " " .. count() .. " " .. eq.count_spawned_npcs({300}) .. " "
    .. tostring(eq.is_npc_spawned({300})))
end"#,
    );
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(text.contains("lists 0 1 1 true"), "{text}");
    assert!(text.contains("made says"), "{text}");
}

/// `GetHateTop` and the typed picks are the mob with the most hate, not the first on the list
/// (`GetMobWithMostHateOnList`); the closest is measured in x and y, skips the mezzed when asked and gives way to the
/// most hated when it is under divine aura (`GetClosestEntOnHateList`); random picks differ within one event. Before,
/// the first entry was the top, the closest client was measured in 3D, and every pick of one millisecond was the same.
#[tokio::test(flavor = "current_thread")]
async fn hate_picks_go_by_hate_distance_and_chance() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_say(e)
  local me = e.self
  local picked, n = {}, 0
  for _ = 1, 64 do
    local name = me:GetHateRandom():GetName()
    if not picked[name] then picked[name], n = true, n + 1 end
  end
  me:Say("top " .. me:GetHateTop():GetName() .. " " .. me:GetHateTopClient():GetName() .. " close "
    .. me:GetHateClosestClient():GetName() .. " " .. me:GetHateClosestClient(true):GetName() .. " random " .. n)
end"#,
        1,
        2,
    );
    let other = *s.entity.clients.keys().find(|&&id| id != cid).unwrap();
    for (id, pos, hate) in [(cid, [1.0, 0.0, 50.0], 10), (other, [5.0, 0.0, 0.0], 500)] {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.position = [pos[0], pos[1], pos[2], 0.0];
        s.npc_add_to_hate_list(nid, id, hate, false);
    }
    let mut told = vec![];
    for (divine_aura, mezzed) in [(false, false), (true, false), (false, true)] {
        let b = &mut s.entity.clients.get_mut(&cid).unwrap().buffs;
        (b.divine_aura, b.mezzed) = (divine_aura, mezzed);
        s.quest_event_npc(
            Event::Say,
            nid,
            Some(EntRef::client(cid.into())),
            "hi",
            0,
            &[],
        );
        s.quest_flush().await;
        told.push(said(&mut s, cid));
    }
    for (text, close) in told
        .iter()
        .zip(["Bench0 Bench0", "Bench1 Bench1", "Bench0 Bench1"])
    {
        let want = format!("top Bench1 Bench1 close {close} random 2");
        assert!(text.contains(&want), "{want}: {text}");
    }
}

/// Two signals queued in one tick: the NPC the first one spawns is there for the second (the C++ adds it at once), so
/// it is not spawned twice, and what the second does to it happens once it is made. Before, the second signal saw no
/// NPC and spawned another.
#[tokio::test(flavor = "current_thread")]
async fn a_spawn_is_seen_by_the_next_event_of_the_tick() {
    let (mut s, cid, nid) = with_spawnable(
        r#"function event_signal(e)
  local list = eq.get_entity_list()
  if not list:IsMobSpawnedByNpcTypeID(300) then
    eq.spawn2(300, 0, 0, 1, 2, 3, 0)
  end
  if e.signal == 2 then
    local made = list:GetMobByNpcTypeID(300)
    made:Say("second says")
    made:SetHP(7)
  end
end"#,
    );
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_event_npc(Event::Signal, nid, None, "2", 0, &[]);
    s.quest_flush().await;
    let made: Vec<_> = s
        .entity
        .npcs
        .values()
        .filter(|n| n.npc_type.npc_id == 300)
        .collect();
    assert_eq!(made.len(), 1, "one spawn");
    assert_eq!(made[0].current_hp, 7);
    let text = said(&mut s, cid);
    assert!(text.contains("second says"), "{text}");
}

/// The NPC `eq.spawn2` returns has its name, position and hit points at once (`EntityList::AddNPC` is inside the
/// call), for its event and for the next one of the tick. Before, a listed one had no name, stood at 0 0 0 and had
/// no hit points.
#[tokio::test(flavor = "current_thread")]
async fn a_spawned_npc_has_its_name_position_and_hp_at_once() {
    let (mut s, cid, nid) = with_spawnable(
        r#"function event_signal(e)
  if e.signal == 1 then eq.spawn2(300, 0, 0, 1, 2, 3, 0) end
  for npc in eq.get_entity_list():GetNPCList().entries do
    if npc:GetNPCTypeID() == 300 then
      e.self:Say("listed " .. e.signal .. " " .. npc:GetName() .. " " .. math.floor(npc:GetX()) .. " "
        .. math.floor(npc:GetY()) .. " " .. math.floor(npc:GetZ()) .. " " .. npc:GetHP() .. " " .. npc:GetMaxHP())
    end
  end
end"#,
    );
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_event_npc(Event::Signal, nid, None, "2", 0, &[]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(text.contains("listed 1 Made 1 2 3 10 10"), "{text}");
    assert!(text.contains("listed 2 Made 1 2 3 10 10"), "{text}");
}

/// The C++ says everything inside the call, so what a promised NPC says stays ahead of what others say after it,
/// in its event and in the next one of the tick. Before, the others' lines went out first.
#[tokio::test(flavor = "current_thread")]
async fn chat_after_a_spawned_npc_s_keeps_its_order() {
    let (mut s, cid, nid) = with_spawnable(
        r#"function event_signal(e)
  if e.signal == 1 then
    eq.spawn2(300, 0, 0, 1, 2, 3, 0):Say("line one")
    e.self:Say("line two")
  else
    eq.get_entity_list():GetMobByNpcTypeID(300):Say("line three")
    e.self:Say("line four")
  end
end"#,
    );
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_event_npc(Event::Signal, nid, None, "2", 0, &[]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    let at = ["one", "two", "three", "four"].map(|n| text.find(&format!("line {n}")));
    assert!(at[0].is_some() && at.is_sorted(), "{at:?} {text}");
}

/// A call that names a promised NPC as its other mob waits for the spawn: a second signal of the tick turns to the NPC
/// the first one spawned. Before, FaceTarget ran while the NPC was not there yet and did nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_call_naming_a_spawned_npc_waits_for_its_spawn() {
    let (mut s, _, nid) = with_spawnable(
        r#"function event_signal(e)
  local made = eq.get_entity_list():GetMobByNpcTypeID(300)
  if made.valid then
    e.self:FaceTarget(made)
  else
    eq.spawn2(300, 0, 0, 100, -70, 0, 0)
  end
end"#,
    );
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_flush().await;
    assert!(!s.entity.npcs[&nid].mv.commands.is_empty(), "it turns");
}

/// A spawn that fails (no such NPC type) takes what the script did with it: nothing stays queued, said or kept on
/// the id it was given.
#[tokio::test(flavor = "current_thread")]
async fn a_failed_spawn_leaves_nothing_on_its_id() {
    let (mut s, cid, nid) = with_spawnable(
        r#"function event_signal(e)
  local made = eq.spawn2(999, 0, 0, 1, 2, 3, 0)
  if made.valid then
    made:SetEntityVariable("x", "1")
    made:SetHP(3)
    made:Say("ghost says")
  end
end"#,
    );
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_flush().await;
    assert!(s.entity.reserved.lock().unwrap().is_empty());
    assert!(s.quest_pending.is_empty());
    assert!(
        s.quest_prox.npc_vars.is_empty(),
        "{:?}",
        s.quest_prox.npc_vars
    );
    let text = said(&mut s, cid);
    assert!(!text.contains("ghost"), "{text}");
}

/// An NPC made later in the same flush does not get a failed spawn's id, so what is still queued for that id
/// does not reach it. Before, it took the id and the actions.
#[tokio::test(flavor = "current_thread")]
async fn a_failed_spawns_id_is_not_reused_while_actions_name_it() {
    use eq_quest_lua::{HostAction, SpawnSlot};
    let (mut s, _, _) = with_spawnable("");
    let Some(SpawnSlot::Reserved(r)) = s.entity.reserve_spawn(999, false) else {
        panic!("no id reserved")
    };
    let spawn = |npc_type, id| {
        crate::quest::Action::Do(HostAction::Spawn {
            npc_type,
            pos: [1.0, 2.0, 3.0, 0.0],
            unique: false,
            grid: 0,
            id,
        })
    };
    s.quest_pending = vec![spawn(999, Some(r)), spawn(300, None)];
    s.quest_flush().await;
    let made: Vec<u32> = s
        .entity
        .npcs
        .values()
        .filter(|n| n.npc_type.npc_id == 300)
        .map(|n| u32::from(n.id))
        .collect();
    assert_eq!(made.len(), 1);
    assert_ne!(made[0], r);
    assert!(s.entity.reserved.lock().unwrap().is_empty());
}

/// EntityList::MessageClose while the speaker is there: a line queued behind a promised NPC is heard even when
/// its speaker is gone by the flush, after the lines queued before it. Before, it went out ahead of them.
#[tokio::test(flavor = "current_thread")]
async fn a_queued_line_outlives_its_speaker() {
    let (mut s, cid, nid) = with_spawnable(
        r#"function event_signal(e)
  eq.spawn2(300, 0, 0, 1, 2, 3, 0):Say("first words")
  e.self:Say("parting words")
end"#,
    );
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.remove_npc(nid);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    let (first, parting) = (text.find("first words"), text.find("parting words"));
    assert!(first.is_some() && first < parting, "{text}");
}

/// A message queued for a client goes with that client: a later one may get its id. Before, it stayed queued.
#[tokio::test(flavor = "current_thread")]
async fn a_queued_message_leaves_with_its_client() {
    let (mut s, cid, _) = with_spawnable("");
    s.quest_pending = vec![crate::quest::Action::Message(
        u32::from(cid),
        15,
        "for the one who left".into(),
    )];
    s.remove_entity(cid, None);
    assert!(s.quest_pending.is_empty());
}

/// Depop on an NPC the same event spawned removes it, as in C++ where it is there at once.
#[tokio::test(flavor = "current_thread")]
async fn a_spawned_npc_can_be_depopped_at_once() {
    let (mut s, _, nid) = with_spawnable(
        r#"function event_signal(e)
  eq.spawn2(300, 0, 0, 1, 2, 3, 0):Depop()
end"#,
    );
    s.quest_event_npc(Event::Signal, nid, None, "1", 0, &[]);
    s.quest_flush().await;
    let left: Vec<_> = s
        .entity
        .npcs
        .values()
        .filter(|n| n.npc_type.npc_id == 300 && !n.p_depop)
        .map(|n| n.id)
        .collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(s.entity.reserved.lock().unwrap().is_empty());
}

/// EVENT_DEATH_COMPLETE of a spell that kills in one hit, before any AI pass: the spell, the corpse's own name, the
/// combat record's start and damage, and no `killed` (NPC::Death passes the corpse alone to the NPC's script,
/// attack.cpp:2988). Before, the spell was 0, `e.corpse` read as the NPC, `combat_start_time` and `damage_received`
/// were 0 and `e.killed` was the NPC.
#[tokio::test(flavor = "current_thread")]
async fn a_death_event_names_the_spell_the_corpse_and_the_combat() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_death_complete(e)
  e.other:Message(15, "spell " .. e.spell:ID() .. " corpse " .. e.corpse:GetName() .. " / " .. e.corpse:GetCleanName()
    .. " self " .. e.self:GetName() .. " fought " .. tostring(e.combat_start_time > 0) .. " took " .. e.damage_received
    .. " killed " .. tostring(e.killed))
end"#,
        1,
        1,
    );
    s.spells
        .insert_for_test(crate::spell_effects::tests::spell(93, 0, -200, 0, true));
    // the script engine holds its own copy of which spells exist
    let mut valid = vec![false; 94];
    valid[93] = true;
    s.quests
        .as_ref()
        .unwrap()
        .set_content(Default::default(), valid);
    let n = s.entity.npcs.get_mut(&nid).unwrap();
    // (the fixture inserts both by hand: a real NPC is spawned, and a caster has hit points)
    n.spawned = true;
    n.combat.add_hate(cid, 100, 50, false);
    s.entity.clients.get_mut(&cid).unwrap().set_combat_hp(100);
    let hit = eq_formulas::combat::DamageHitInfo {
        damage_done: 200,
        ..Default::default()
    };
    s.apply_damage(cid, nid, &hit, Some((93, false)), false)
        .await;
    s.quest_flush().await;
    let text = said(&mut s, cid);
    // 100 hit points lost to the blow, 400 more by `SetHP(-500)` of a mob that died (attack.cpp:4276-4283)
    assert!(
        text.contains(
            "spell 93 corpse Bench_Tester`s_corpse1000 / Bench Tester`s corpse self Bench_Tester fought true took 600 killed nil"
        ),
        "{text}"
    );
}

/// `Mob:GetMR()` and the other resists are `Client::GetMR` (the total of `CalcResists`) for a player and `Mob::GetMR`
/// (base and buffs, mob.h:625) for an NPC. Before, a player's read 0 and an NPC's buffs did not count.
#[tokio::test(flavor = "current_thread")]
async fn resist_getters_answer_the_totals_the_zone_uses() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_say(e)
  local c, n = e.other, e.self
  c:Message(15, "client " .. c:GetMR() .. " " .. c:GetFR() .. " " .. c:GetCR() .. " " .. c:GetPR() .. " " .. c:GetDR()
    .. " npc " .. n:GetMR())
end"#,
        1,
        1,
    );
    s.entity.npcs.get_mut(&nid).unwrap().mob.buffs.stats.mr = 30;
    let m = s.fighter(cid).unwrap();
    assert!(m.mr > 0 && m.cr > 0, "{} {}", m.mr, m.cr);
    let init = Some(EntRef::client(u32::from(cid)));
    s.quest_event_npc(Event::Say, nid, init, "hail", 0, &[]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    let want = format!("client {} {} {} {} {} npc 30", m.mr, m.fr, m.cr, m.pr, m.dr);
    assert!(text.contains(&want), "want {want}: {text}");
}

/// `Mob:GetLevelCon(my, other)` compares the two levels given (lua_mob.cpp:252), `GetLevelCon(other)` the mob's own with
/// the one given, and a player is trackable (`Mob::trackable`). Before, the two-argument form took its first level as the
/// other's and a player read as not trackable.
#[tokio::test(flavor = "current_thread")]
async fn level_con_of_two_levels_and_a_trackable_player() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_say(e)
  e.other:Message(15, "con " .. e.self:GetLevelCon(1, 1) .. " " .. e.self:GetLevelCon(50, 1) .. " " .. e.self:GetLevelCon(1)
    .. " tracked " .. tostring(e.other:IsTrackable()))
end"#,
        1,
        1,
    );
    s.entity.npcs.get_mut(&nid).unwrap().level = 50;
    let init = Some(EntRef::client(u32::from(cid)));
    s.quest_event_npc(Event::Say, nid, init, "hail", 0, &[]);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    let con = |my, other| s.rules.f().level_con(&s.rules.formula, my, other);
    assert_ne!(con(1, 1), con(50, 1), "the two forms tell apart");
    let want = format!(
        "con {} {} {} tracked true",
        con(1, 1),
        con(50, 1),
        con(50, 1)
    );
    assert!(text.contains(&want), "want {want}: {text}");
}

/// Until `is_zone_loaded` the zone's own script is not found and `global_zone.lua` alone hears the spawns
/// (`GetQIByZoneQuest`, quest_parser_collection.cpp:1552); afterwards both do. Before, `zone.lua` heard the first spawns
/// of a boot.
#[tokio::test(flavor = "current_thread")]
async fn the_zone_script_does_not_hear_the_spawns_of_the_boot() {
    let zone = r#"
function event_spawn_zone(e)
  for c in eq.get_entity_list():GetClientList().entries do
    c:Message(15, "zone heard " .. e.other:GetName())
  end
end"#;
    let (mut s, cid, nid) = populated_with_zone("", zone, 1, 1);
    let spawn = |s: &mut Server| {
        let other = Some(EntRef::npc(u32::from(nid)));
        let args = eq_quest_lua::ZoneArgs {
            other,
            ..Default::default()
        };
        s.quest_event_zone(Event::SpawnZone, "", 0, args);
    };
    s.quests_set_loaded(false);
    spawn(&mut s);
    s.quest_flush().await;
    assert!(!said(&mut s, cid).contains("zone heard"));
    s.quests_set_loaded(true);
    spawn(&mut s);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(text.contains("zone heard Bench_Tester"), "{text}");
}

/// EVENT_DEATH_ZONE of the zone controller: `e.killed` is the dying NPC and `e.corpse` its corpse, though both have its
/// entity id (`args = { corpse, this }`, attack.cpp:3012-3030). Before, `e.killed` read as the corpse.
#[tokio::test(flavor = "current_thread")]
async fn the_zone_controller_tells_the_killed_npc_from_its_corpse() {
    let (mut s, cid, nid) = populated_with("", 1, 1);
    let dir = std::env::temp_dir().join(format!("zz_death_zone_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("testzone")).unwrap();
    std::fs::write(
        dir.join("testzone/zone_controller.lua"),
        r#"function event_death_zone(e)
  e.other:Message(15, "self " .. e.self:GetName() .. " killed " .. e.killed:GetName() .. " corpse " .. e.corpse:GetName())
end"#,
    )
    .unwrap();
    s.quests = Some(Quests::start(
        vec![dir.clone()],
        vec![],
        "testzone",
        0,
        vec![],
        HashMap::new(),
        (1, 0, "Test".into()),
        None,
    ));
    assert!(s.spawn_zone_controller());
    let dying = s.entity.npcs.remove(&nid).unwrap();
    s.entity.corpses.insert(
        nid,
        crate::death::Corpse {
            position: [0.0; 4],
            spawn: {
                let mut sp = dying.create_spawn_packet(&s.rules);
                crate::pod::strn0cpy(&mut sp.spawn.name, &crate::death::corpse_name(&dying, b'`'));
                sp
            },
            decay: crate::timer::Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(10, 0),
            player: None,
        },
    );
    let hit = eq_formulas::combat::DamageHitInfo::default();
    crate::quest::WHOLE_ZONE_SNAPSHOTS.with(|c| c.set(0));
    s.quest_npc_death_complete(&dying, Some(cid), Some(cid), &hit, Some(nid), None);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(
        text.contains("self zone_controller")
            && text.contains("killed Bench_Tester corpse Bench_Tester`s_corpse1000"),
        "{text}"
    );
    // the event brings the controller with it: the zone is not asked for all of its entities
    assert_eq!(crate::quest::WHOLE_ZONE_SNAPSHOTS.with(|c| c.get()), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A kill before the next quest pass: EVENT_HATE_LIST "joined" for the killer, then "left" as the dead NPC's list is
/// wiped (hate_list.cpp:50, attack.cpp:2969), both before EVENT_DEATH_COMPLETE. Before, neither was raised.
#[tokio::test(flavor = "current_thread")]
async fn a_dying_npc_tells_who_joined_and_left_its_hate_list() {
    let (mut s, cid, nid) = populated_with(
        r#"function event_hate_list(e) e.other:Message(15, "[" .. e.self:GetName() .. " joined " .. tostring(e.joined) .. "]") end
function event_death_complete(e) e.other:Message(15, "[complete]") end"#,
        1,
        1,
    );
    s.quest_poll_state_events();
    let n = s.entity.npcs.get_mut(&nid).unwrap();
    n.combat.add_hate(cid, 100, 50, false);
    let hit = eq_formulas::combat::DamageHitInfo::default();
    s.npc_death(nid, cid, &hit, None, None).await;
    s.quest_flush().await;
    let text = said(&mut s, cid);
    let at = |line: &str| {
        text.find(line)
            .unwrap_or_else(|| panic!("no {line}: {text}"))
    };
    let joined = at("[Bench_Tester joined true]");
    let left = at("[Bench_Tester joined false]");
    assert!(joined < left && left < at("[complete]"), "{text}");
}

/// The `modify_stat_` variables an NPC's scaling leaves raise EVENT_ENTITY_VARIABLE_SET before EVENT_SPAWN
/// (`NPC::ModifyNPCStat` calls `SetEntityVariable`, npc.cpp:2270). Before, they were set with no event.
#[tokio::test(flavor = "current_thread")]
async fn a_scaled_stat_raises_the_entity_variable_event_at_spawn() {
    let (mut s, cid, nid) = populated_with(
        r#"local function tell(text)
  for c in eq.get_entity_list():GetClientList().entries do c:Message(15, text) end
end
function event_entity_variable_set(e) tell("[" .. e.variable_name .. "=" .. e.variable_value .. "]") end
function event_spawn(e) tell("[spawn " .. e.self:GetEntityVariable("modify_stat_atk") .. "]") end"#,
        1,
        1,
    );
    let t = s.entity.npcs.remove(&nid).unwrap().npc_type.clone();
    let mut npc = Npc::new(t, 0, [0.0; 4], None);
    npc.modified_stats
        .push(("modify_stat_atk".into(), "5".into()));
    s.add_npc(npc);
    s.quest_flush().await;
    let text = said(&mut s, cid);
    let at = |line: &str| {
        text.find(line)
            .unwrap_or_else(|| panic!("no {line}: {text}"))
    };
    assert!(at("[modify_stat_atk=5]") < at("[spawn 5]"), "{text}");
}

/// A server whose scripts keep the Perl event names (`ZoneHooks::lua_own_event_names`).
pub(crate) struct OwnNames;

impl crate::hooks::ZoneHooks for OwnNames {
    fn lua_own_event_names(&self) -> bool {
        true
    }
}

/// An NPC that attacks and kills a player: vanilla Lua runs `event_slay` once and none of `event_aggro`, `event_attack`,
/// `event_npc_slay` (`ConvertLuaEvent`; attack.cpp:1918 raises EVENT_SLAY alone for a player). With the hook on, the
/// three run under their own names, a player's death included. The engine is the zone's own (`quests_start`).
#[tokio::test(flavor = "current_thread")]
async fn a_server_can_keep_the_perl_event_names() {
    for own in [false, true] {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        if own {
            s.hooks = Arc::new(OwnNames);
        }
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let dir = std::env::temp_dir().join(format!("zz_own_names_{own}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("quests/global")).unwrap();
        let add = |name: &str| {
            format!(
                "function event_{name}(e) e.self:SetEntityVariable('log', e.self:GetEntityVariable('log') .. '{name},') end\n"
            )
        };
        let script: String = ["aggro", "attack", "slay", "npc_slay"].map(add).concat();
        std::fs::write(dir.join("quests/global/global_npc.lua"), script).unwrap();
        s.cfg.dir = dir.clone();
        s.cfg.quest_dir = "quests".into();
        s.quests_start(true);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Victim".to_vec();
        c.level = 5;
        c.set_combat_hp(10);
        let cid = s.entity.add_client(c);
        let t = Arc::new(NpcType {
            npc_id: 100,
            name: "a_brute".into(),
            max_hp: 100,
            current_hp: 100,
            level: 5,
            ..Default::default()
        });
        let nid = s.add_npc(Npc::new(t, 0, [0.0; 4], None));
        // EVENT_ATTACK: 12 seconds after the last hit on the NPC
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .attacked_timer
            .trigger();
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: 1,
            ..Default::default()
        };
        s.apply_damage(cid, nid, &hit, None, false).await;
        s.quest_flush().await;
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .combat
            .add_hate(cid, 10, 0, false);
        // AI_Event_Engaged: EVENT_AGGRO for the client that drew it in
        s.ai_event_engaged(nid);
        let kill = eq_formulas::combat::DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(nid, cid, &kill, None, false).await;
        s.quest_flush().await;
        let log = s
            .quest_prox
            .npc_vars
            .get(&(nid, "log".to_string()))
            .cloned()
            .unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        let ran = |name: &str| log.split(',').filter(|e| *e == name).count();
        assert_eq!(ran("slay"), 1, "own {own}: {log}");
        for name in ["attack", "npc_slay"] {
            assert_eq!(ran(name), usize::from(own), "own {own} {name}: {log}");
        }
        // drawn into combat by the client's hit
        assert_eq!(ran("aggro") > 0, own, "own {own}: {log}");
    }
}

/// The zone raises some events only for a script that names them: an encounter's `eq.register_npc_event(Event.hate_list, ..)`
/// names one too. Before, only the handler name `event_hate_list` counted, so a registration alone never ran.
#[test]
fn a_registration_by_the_event_table_counts_as_a_mention() {
    let dir = std::env::temp_dir().join(format!("zz_mention_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("global/encounters")).unwrap();
    std::fs::write(
        dir.join("global/encounters/x.lua"),
        "eq.register_npc_event(Event.hate_list, -1, function(e) end)",
    )
    .unwrap();
    let q = Quests::start(
        vec![dir.clone()],
        vec![],
        "testzone",
        0,
        vec![],
        HashMap::new(),
        (1, 0, "Test".into()),
        None,
    );
    assert!(q.event_mentioned("event_hate_list"));
    assert!(!q.event_mentioned("event_group_change"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A direct spell on an NPC not yet fighting: EVENT_COMBAT comes from `AddToHateList`, before the damage events, and
/// those carry the call's `avoidable` (false for a spell, true for a swing, or what a script's `Damage` passed).
/// Before, the damage events came first and always said avoidable.
#[tokio::test(flavor = "current_thread")]
async fn damage_events_follow_the_combat_event_and_say_what_was_avoidable() {
    let (mut s, cid, nid) = populated_with(
        r#"local function add(e, k) e.self:SetEntityVariable('log', e.self:GetEntityVariable('log') .. k .. ',') end
function event_combat(e) add(e, 'combat') end
function event_damage_taken(e) add(e, tostring(e.is_avoidable) .. e.buff_slot) end"#,
        1,
        1,
    );
    let n = s.entity.npcs.get_mut(&nid).unwrap();
    n.spawned = true;
    n.combat.add_hate(cid, 10, 0, false);
    s.entity.clients.get_mut(&cid).unwrap().set_combat_hp(100);
    let hit = eq_formulas::combat::DamageHitInfo {
        damage_done: 1,
        ..Default::default()
    };
    s.apply_damage(cid, nid, &hit, Some((93, false)), false)
        .await;
    s.apply_damage(cid, nid, &hit, None, false).await;
    // a script's `Mob:Damage(.., avoidable = false, buffslot 2)`
    s.damage_opts = Some((false, 2));
    s.apply_damage(cid, nid, &hit, None, false).await;
    s.damage_opts = None;
    s.quest_flush().await;
    assert_eq!(
        s.quest_prox.npc_vars[&(nid, "log".to_string())],
        "combat,false-1,true-1,false2,"
    );
}

/// `Damage(this, amount, 0, SkillEvocation, false)`: damage to oneself is an unavoidable Evocation hit (skill 24).
#[tokio::test(flavor = "current_thread")]
async fn damage_to_oneself_is_unavoidable_evocation() {
    let (mut s, _cid, nid) = populated_with(
        r#"function event_damage_taken(e)
  e.self:SetEntityVariable('log', e.skill_id .. tostring(e.is_avoidable) .. e.buff_slot)
end"#,
        1,
        1,
    );
    s.entity.npcs.get_mut(&nid).unwrap().spawned = true;
    s.self_damage(nid, 1).await;
    s.quest_flush().await;
    assert_eq!(s.damage_opts, None);
    assert_eq!(
        s.quest_prox.npc_vars[&(nid, "log".to_string())],
        "24false-1"
    );
}

/// A stat handler that changes two stats for every one it hears of would double the queue each round; the events of one
/// NPC stop after a bound, so the queue drains.
#[tokio::test(flavor = "current_thread")]
async fn a_stat_handler_that_feeds_itself_runs_out() {
    let (mut s, _cid, nid) = populated_with(
        r#"function event_entity_variable_set(e)
  e.self:ModifyNPCStat('atk', '1')
  e.self:ModifyNPCStat('ac', '1')
end
event_entity_variable_update = event_entity_variable_set"#,
        1,
        1,
    );
    s.quest_do(eq_quest_lua::HostAction::ModifyNpcStat {
        id: u32::from(nid),
        stat: "atk".into(),
        value: "1".into(),
    })
    .await;
    s.quest_flush().await;
    s.quest_flush().await;
    assert!(s.quest_pending.is_empty(), "{}", s.quest_pending.len());
}

/// A killed NPC's corpse is what `Corpse::Corpse(NPC*)` makes (zone/corpse.cpp): the NPC's race (not its
/// model), textures and size, always humanoid; and the loot events read its NPC type.
#[tokio::test(flavor = "current_thread")]
async fn a_killed_npcs_corpse_is_looted_with_its_type() {
    use crate::item_data::{Fut, ItemData, ItemSource};
    struct One(Arc<ItemData>);
    impl ItemSource for One {
        fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
            (id == self.0.ID).then(|| self.0.clone())
        }
        fn load<'a>(
            &'a mut self,
            _: &'a crate::db::Db,
            _: &'a crate::rules::Rules,
            _: Vec<u32>,
        ) -> Fut<'a> {
            Box::pin(async { Ok(()) })
        }
    }
    let (mut s, cid, nid) = populated_with_zone(
        "",
        r#"function event_death_zone(e) e.corpse:SetEntityVariable("mark", "x") end
function event_loot_zone(e)
  e.other:Message(15, "looted type " .. e.corpse:GetNPCTypeID() .. " " .. e.corpse:GetEntityVariable("mark"))
end"#,
        1,
        1,
    );
    let mut d: ItemData = eq_rof2::pod::zeroed();
    d.ID = 1001;
    s.items.source = Box::new(One(Arc::new(d)));
    {
        let n = s.entity.npcs.get_mut(&nid).unwrap();
        (n.race, n.use_model, n.bodytype, n.size) = (5, 60, 7, 6.5);
        (n.texture, n.helmtexture) = (2, 3);
        n.combat.add_hate(cid, 100, 50, false);
    }
    let hit = eq_formulas::combat::DamageHitInfo {
        damage_done: 100,
        ..Default::default()
    };
    crate::timer::set_for_test(1_000);
    s.npc_death(nid, cid, &hit, None, None).await;
    let c = &s.entity.corpses[&nid];
    assert_eq!({ c.spawn.spawn.bodytype }, 1);
    let i = s.corpse_info(c);
    assert_eq!((i.race, i.base_race, i.bodytype), (5, 5, 1));
    assert_eq!((i.texture, i.helmtexture), (2, 3));
    let get = |key| s.quest_mob_get(nid, key, [0.0, 0.0]);
    assert_eq!(get("GetBaseSize"), Some(6.5));
    assert_eq!(get("GetOrigBodyType"), Some(1.0));

    let c = s.entity.corpses.get_mut(&nid).unwrap();
    c.loot.being_looted_by = Some(cid);
    c.loot.request_type = crate::corpse::LootRequestType::SelfLoot;
    c.loot.items.push(crate::loot::LootItem {
        item_id: 1001,
        lootslot: 23,
        charges: 1,
        ..Default::default()
    });
    s.entity.clients.get_mut(&cid).unwrap().items.loaded = true;
    let mut p = [0u8; 16];
    p[0..2].copy_from_slice(&nid.to_le_bytes());
    p[8..10].copy_from_slice(&23u16.to_le_bytes());
    crate::timer::set_for_test(2_000);
    s.handle_loot_item(cid, &p).await;
    s.quest_flush().await;
    let text = said(&mut s, cid);
    assert!(text.contains("looted type 100 x"), "{text}");
}

/// A departed NPC's line queued a second time during the flush keeps the clients that heard its death. Before,
/// the second wait dropped them.
#[tokio::test(flavor = "current_thread")]
async fn a_line_queued_again_keeps_its_listeners() {
    use crate::quest::Action;
    let (mut s, cid, _) = with_spawnable("");
    s.quest_prox.departed = Some((999, "Gone".into(), [0.0; 3]));
    s.quest_prox.departed_listeners = vec![cid];
    s.quest_pending = vec![Action::Say(999, "first".into())];
    s.quest_apply(vec![Action::Say(999, "second".into())]);
    let Some(Action::Left(l)) = s.quest_pending.last() else {
        panic!("the line waits");
    };
    assert_eq!(l.2, [cid]);
}
