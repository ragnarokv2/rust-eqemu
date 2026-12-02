//! Timing of the quest event path in a populated zone (not a correctness test: run by hand).
//! `cargo test --release -p rust-zone quest_bench -- --ignored --nocapture`
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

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
    let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
    let mut first = 0;
    for i in 0..CLIENTS {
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
    for i in 0..NPCS {
        let t = if i == 0 { scripted.clone() } else { plain.clone() };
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
    let t = Instant::now();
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
    let said = said(&mut s, cid);
    assert!(said.contains("Hello, Bench0."), "{said}");
    assert!(said.contains(&format!("npcs {NPCS}")), "{said}");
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
    let t = Instant::now();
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
