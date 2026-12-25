//! Quest scripts against the real zone (test only): the real Lua engine runs a script that calls every
//! bound function with hostile arguments, and everything it asked of the zone (summon items, money, spawns,
//! zoning, mob changes, signals, timers ...) is applied by the zone with whatever extreme values the script
//! passed. A panic on the engine thread or in the zone's handling, a hang, or a broken zone afterwards
//! (a client or NPC that cannot be read any more) is a bug. `LUA_ZONE_SEEDS` (default 3) sizes it.

use std::sync::Mutex;

use eq_quest_lua::EntRef;

use crate::client::{Client, ClientState, ConnState};
use crate::item_data::{DbItems, ItemData};
use crate::quest::Event;

static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

const SCRIPT: &str = r#"
local unpack = table.unpack or unpack
local SEED = __SEED__
math.randomseed(SEED)
local huge = string.rep("A", 70000)
local NIL = {}
local NAMES = __NAMES__
local function pool(e)
  return {
    NIL, NIL, true, false, 0, 1, -1, 2, 3, 5, 9001, 9002, 23, 33, 100, 2147483647, -2147483648, 4294967295,
    4294967296, 1e308, -1e308, 0.5, 0/0, math.huge, -math.huge, "", "x", "1", "-1", "%s%d", huge, "1,2^3,4",
    {}, {1, 2, 3}, function() end, e.self, e.other, e.self, e.other,
  }
end
local function pick(p)
  local v = p[math.random(#p)]
  if v == NIL then return nil end
  return v
end
local function args(p)
  local n = math.random(0, 6)
  local a = {n = n}
  for i = 1, n do a[i] = pick(p) end
  return a
end
-- the calls that would make the zone itself go away are the server's own business, not a script's
local skip = {depop_zone = true, repop_zone = true, zone = true, shutdown = true, camp = true}
function event_say(e)
  local p = pool(e)
  for _, obj in ipairs({e.self, e.other}) do
    for _, name in ipairs(NAMES) do
      if not skip[name] then
        local ok, f = pcall(function() return obj[name] end)
        if ok and type(f) == "function" then
          for r = 1, 2 do
            local a = args(p)
            pcall(f, obj, unpack(a, 1, a.n))
          end
        end
      end
    end
  end
  for name, f in pairs(eq) do
    if type(f) == "function" and not skip[name] then
      for r = 1, 2 do
        local a = args(p)
        pcall(f, unpack(a, 1, a.n))
      end
    end
  end
  e.self:Say("fuzz script finished")
  return 0
end
"#;

fn bound_names() -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for src in [
        include_str!("../../eq-quest-lua/src/api.rs"),
        include_str!("../../eq-quest-lua/src/api/ent.rs"),
        include_str!("../../eq-quest-lua/src/api/entity_list.rs"),
        include_str!("../../eq-quest-lua/src/api/eq.rs"),
        include_str!("../../eq-quest-lua/src/api/group.rs"),
        include_str!("../../eq-quest-lua/src/api/inventory.rs"),
        include_str!("../../eq-quest-lua/src/api/item_inst.rs"),
        include_str!("../../eq-quest-lua/src/api/raid.rs"),
        include_str!("../../eq-quest-lua/src/api/spawn.rs"),
        include_str!("../../eq-quest-lua/src/cz_api.rs"),
        include_str!("../../eq-quest-lua/src/data_api.rs"),
        include_str!("../../eq-quest-lua/src/eq_misc.rs"),
        include_str!("../../eq-quest-lua/src/expedition_api.rs"),
        include_str!("../../eq-quest-lua/src/instance_api.rs"),
    ] {
        for key in ["add_method(\"", "add_method_mut(\"", "read!(\"", "def!(\""] {
            let mut rest = src;
            while let Some(i) = rest.find(key) {
                rest = &rest[i + key.len()..];
                if let Some(j) = rest.find('"') {
                    let n = &rest[..j];
                    if !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_') {
                        names.insert(n.to_string());
                    }
                }
            }
        }
    }
    // register.rs binds with `eq.set`, which the keys above do not see
    names.extend(["register_command", "register_setting", "get_setting"].map(String::from));
    // a binding file missing from the list above would quietly shrink the fuzzing
    assert!(names.len() >= 569, "only {} bound names", names.len());
    names.into_iter().collect()
}

fn item(id: u32, name: &str) -> ItemData {
    let mut d: ItemData = eq_rof2::pod::zeroed();
    d.ID = id;
    d.Icon = 100 + id;
    d.Size = 1;
    d.StackSize = 20;
    d.Stackable = 1;
    crate::pod::strn0cpy(&mut d.Name, name.as_bytes());
    d
}

#[tokio::test(flavor = "current_thread")]
async fn real_scripts_with_hostile_arguments_leave_the_zone_working() {
    let seeds: u64 = std::env::var("LUA_ZONE_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    // only this test's thread and the quest engine's thread are looked at; every other panic (other tests run
    // in the same process) goes to the hook that was there
    let mine = std::thread::current().name().map(str::to_string);
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let t = std::thread::current();
        let relevant =
            t.name() == Some("quests") || (mine.is_some() && t.name() == mine.as_deref());
        if !relevant {
            prev(info);
            return;
        }
        let loc = info
            .location()
            .map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        eprintln!("PANIC at {loc}: {msg}");
        if let Ok(mut p) = PANICS.lock() {
            p.push(format!("{loc}: {msg}"));
        }
    }));
    crate::fuzz::quiet_console();
    let dir = std::env::temp_dir().join(format!("zz_zonefuzz_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for seed in 1..=seeds {
        let script = SCRIPT.replace("__SEED__", &seed.to_string()).replace(
            "__NAMES__",
            &format!(
                "{{{}}}",
                bound_names()
                    .iter()
                    .map(|n| format!("{n:?}"))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        );
        let qdir = dir.join("quests/qeynos2");
        std::fs::create_dir_all(&qdir).unwrap();
        std::fs::write(qdir.join("Fuzz_Guard.lua"), &script).unwrap();
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.cfg.dir = dir.clone();
        s.cfg.quest_dir = "quests/".into();
        s.cfg.lua_module_dir = "lua_modules/".into();
        let (tx, _wrx) = tokio::sync::mpsc::unbounded_channel();
        s.world
            .on_event(&crate::servertalk::LinkEvent::Connected(tx));
        let mut src = DbItems::default();
        src.insert(item(9001, "Zone Fuzz Item"));
        src.insert(item(9002, "Zone Fuzz Other"));
        s.items.source = Box::new(src);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 1;
        c.name = b"Tester".to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.items.loaded = true;
        c.level = 30;
        c.class_ = 1;
        c.race = 1;
        c.max_hp = 500;
        let mut me = s.entity.add_client(c);
        let npc = {
            let t = crate::npc_types::NpcType {
                name: "Fuzz_Guard".into(),
                level: 20,
                max_hp: 500,
                current_hp: 500,
                ..Default::default()
            };
            s.add_npc(crate::npc::Npc::new(
                std::sync::Arc::new(t),
                0,
                [1.0, 2.0, 3.0, 0.0],
                None,
            ))
        };
        s.quests_start(true);
        for round in 0..3 {
            s.quest_event_npc(
                Event::Say,
                npc,
                Some(EntRef::client(u32::from(me))),
                "x",
                0,
                &[],
            );
            s.quest_flush().await;
            // the zone still works: the client and the NPC can be read and a packet handled
            // a script's client:Kill() leaves a corpse under the old id, so the client is found again
            me = *s
                .entity
                .clients
                .iter()
                .find(|(_, c)| c.character_id == 1)
                .unwrap_or_else(|| panic!("seed {seed} round {round}: the client is gone"))
                .0;
            let out: usize = s.entity.clients.values().map(|c| c.outbox.len()).sum();
            eprintln!("seed {seed} round {round}: {out} packets reached the clients");
            assert!(
                out > 0,
                "seed {seed} round {round}: the script did not run to its end"
            );
            for c in s.entity.clients.values_mut() {
                c.outbox.clear();
            }
            crate::fuzz::drop_console_lines();
        }
    }
    let mut p = PANICS.lock().map(|p| p.clone()).unwrap_or_default();
    p.sort();
    p.dedup();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(p.is_empty(), "{p:#?}");
}
