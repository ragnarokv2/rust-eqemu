//! A fuzz of the Lua boundary (test only): a quest script calls every function bound to an NPC, a client,
//! the entity list and the `eq` table with random arguments of every Lua type, nil, extreme numbers,
//! huge strings and other objects, and every event is fired with missing and extreme fields. A Rust panic
//! (including a RefCell borrow clash in the host) or a hang is a bug; a Lua error is the expected answer to a
//! wrong call. `LUA_FUZZ_SEEDS` (default 6) and `LUA_FUZZ_ROUNDS` (default 3) size it.

use super::*;

/// the Lua side: walks the methods of the objects and the `eq` table and calls them with random arguments
const FUZZ: &str = r#"
local unpack = table.unpack or unpack
local SEED = __SEED__
local ROUNDS = __ROUNDS__
math.randomseed(SEED)
local huge = string.rep("A", 70000)
local NIL = {}
local function pool(e)
  return {
    NIL, NIL, true, false, 0, 1, -1, 2, 7, 3, 8, 23, 33, 100, 2147483647, -2147483648, 4294967295, 4294967296,
    9007199254740993, 1e308, -1e308, 0.5, -0.5, 0/0, math.huge, -math.huge, "", "x", "1", "-1", "%s%d", huge,
    "1,2^3,4", {}, {1, 2, 3}, {a = 1}, function() end, e.self, e.other, e.trade, e.self, e.other,
    coroutine.create(function() end),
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
local calls = 0
local counts = {}
local function hammer(label, tbl, self_obj, p)
  local names = {}
  for k, v in pairs(tbl) do
    if type(v) == "function" then names[#names + 1] = k end
  end
  table.sort(names)
  counts[label] = (counts[label] or 0) + #names
  for _, name in ipairs(names) do
    for r = 1, ROUNDS do
      local a = args(p)
      calls = calls + 1
      if self_obj ~= nil then
        pcall(tbl[name], self_obj, unpack(a, 1, a.n))
      else
        pcall(tbl[name], unpack(a, 1, a.n))
      end
    end
  end
end
local NAMES = __NAMES__
-- the methods of a bound object are not listed by Lua: the names come from the binding sources
local function methods_of(obj)
  local m = {}
  for _, name in ipairs(NAMES) do
    local ok, f = pcall(function() return obj[name] end)
    if ok and type(f) == "function" then m[name] = f end
  end
  return m
end
function event_say(e)
  local p = pool(e)
  for _, obj in ipairs({e.self, e.other, eq.get_entity_list()}) do
    local m = methods_of(obj)
    if m then hammer("obj" .. _, m, obj, p) end
  end
  hammer("eq", eq, nil, p)
  e.self:Say("calls " .. calls .. " obj1=" .. (counts.obj1 or 0) .. " obj2=" .. (counts.obj2 or 0) .. " obj3=" .. (counts.obj3 or 0) .. " eq=" .. (counts.eq or 0))
end
"#;

/// every event handler reads what an event has to offer without checking that it is there
const EVENTS: &str = r#"
local function touch(e)
  for _, k in ipairs({"self", "other", "trade", "data", "item", "corpse", "spell", "door", "object", "signal",
      "timer", "wp", "ldon", "popup_id", "text", "target", "killer", "damage", "zone_id", "instance_id"}) do
    local v = e[k]
    if type(v) == "userdata" then
      pcall(function() v:GetName() v:GetID() v:IsNPC() v:IsClient() v:GetX() end)
    end
  end
  pcall(function() e.self:Say(tostring(e.data) .. tostring(e.signal) .. tostring(e.timer)) end)
  pcall(function() return e.other:GetName() end)
  pcall(function() return e.trade.item1:GetID() end)
  return 0
end
"#;

/// the names bound with `add_method("Name"`, `add_method_mut("Name"`, `read!("Name"` and `def!("Name"` in the
/// binding sources
fn bound_names() -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for src in [
        include_str!("../api.rs"),
        include_str!("../api/ent.rs"),
        include_str!("../api/entity_list.rs"),
        include_str!("../api/eq.rs"),
        include_str!("../api/group.rs"),
        include_str!("../api/inventory.rs"),
        include_str!("../api/item_inst.rs"),
        include_str!("../api/raid.rs"),
        include_str!("../api/spawn.rs"),
        include_str!("../cz_api.rs"),
        include_str!("../data_api.rs"),
        include_str!("../eq_misc.rs"),
        include_str!("../expedition_api.rs"),
        include_str!("../instance_api.rs"),
        include_str!("../bindings.rs"),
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
    assert!(names.len() >= 579, "only {} bound names", names.len());
    names.into_iter().collect()
}

fn event_script(seed: u64, rounds: u32) -> String {
    let list: Vec<String> = bound_names().iter().map(|n| format!("{n:?}")).collect();
    let mut s = FUZZ
        .replace("__NAMES__", &format!("{{{}}}", list.join(",")))
        .replace("__SEED__", &seed.to_string())
        .replace("__ROUNDS__", &rounds.to_string());
    s.push_str(EVENTS);
    for ev in Event::ALL {
        if ev != Event::Say {
            s.push_str(&format!(
                "function {}(e) return touch(e) end\n",
                ev.lua_name()
            ));
        }
    }
    s
}

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

thread_local! {
    /// where a panic happened and what it said (mlua turns a panic in a bound function into a script error, so the
    /// hook is what sees it)
    static PANICS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[test]
fn quest_scripts_calling_every_binding_with_hostile_arguments_never_panic() {
    let seeds = env("LUA_FUZZ_SEEDS", 6);
    let rounds = env("LUA_FUZZ_ROUNDS", 3) as u32;
    // a hang is a bug: stop the run with a message instead of waiting for the CI timeout
    let beat = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    {
        let beat = beat.clone();
        std::thread::spawn(move || {
            let mut last = u64::MAX;
            let mut stuck = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
                let now = beat.load(Ordering::Relaxed);
                stuck = if now == last { stuck + 1 } else { 0 };
                last = now;
                if stuck >= 12 {
                    eprintln!("LUA FUZZ HANG: no progress for 60 s (counter {now})");
                    std::process::exit(86);
                }
            }
        });
    }
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        PANICS.with(|p| p.borrow_mut().push(format!("{loc}: {msg}")));
    }));
    let mut failures: Vec<String> = vec![];
    for seed in 1..=seeds {
        beat.fetch_add(1, Ordering::Relaxed);
        let d = Dir::new();
        d.put("testzone/Guard-Bob.lua", &event_script(seed, rounds));
        let (q, host) = engine(&d);
        host.add_mob(7, EntKind::Npc, "Guard_Bob00", [10.0, 20.0, 30.0, 128.0]);
        host.add_mob(8, EntKind::Npc, "Bystander", [11.0, 21.0, 31.0, 0.0]);
        host.add_mob(3, EntKind::Client, "Tester", [12.0, 22.0, 32.0, 64.0]);
        host.mobs.borrow_mut().get_mut(&3).unwrap().items = vec![1001, 1002];
        let long = "\u{e9}".repeat(5000);
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
            // every event with the other party missing, an unknown entity, a huge string and extreme numbers
            for ev in Event::ALL {
                let cases: Vec<(Option<EntRef>, &str, u32, Vec<EntRef>)> = vec![
                    (None, "", 0, vec![]),
                    (
                        Some(EntRef::client(9999)),
                        "x",
                        u32::MAX,
                        vec![EntRef::npc(9999)],
                    ),
                    (
                        Some(EntRef::npc(NPC)),
                        "9999999999,-1,\0",
                        0x8000_0000,
                        vec![EntRef::client(CLIENT), EntRef::npc(NPC)],
                    ),
                    (Some(EntRef::client(CLIENT)), long.as_str(), 1, vec![]),
                ];
                for (init, data, extra, extras) in cases {
                    beat.fetch_add(1, Ordering::Relaxed);
                    q.event_npc(ev, NPC, init, data, extra, &extras);
                    q.event_npc(ev, 9999, init, data, extra, &extras);
                    q.event_player(ev, CLIENT, data, extra);
                    q.event_player(ev, 9999, data, extra);
                }
            }
            q.event_npc_trade(
                NPC,
                EntRef::client(CLIENT),
                &TradeData {
                    items: vec![
                        Some(ItemInfo {
                            id: u32::MAX,
                            charges: i32::MIN,
                            name: String::new(),
                            stackable: true,
                            ..Default::default()
                        }),
                        None,
                        None,
                        None,
                    ],
                    platinum: u32::MAX,
                    gold: u32::MAX,
                    silver: u32::MAX,
                    copper: u32::MAX,
                },
            );
        }));
        if run.is_err() {
            failures.push(format!(
                "seed {seed}: a Rust panic reached the engine boundary"
            ));
        }
        for e in q.errors() {
            if e.contains("panic") || e.contains("already borrowed") || e.contains("BorrowMut") {
                failures.push(format!("seed {seed}: {e}"));
            }
        }
        if std::env::var("LUA_FUZZ_TRACE").is_ok() {
            for e in q.errors() {
                eprintln!(
                    "  script error: {}",
                    e.chars().take(300).collect::<String>()
                );
            }
        }
        for c in host.calls().iter().filter(|c| c.contains("calls ")).take(1) {
            eprintln!("  {c}");
        }
        let said = host.calls().iter().filter(|c| c.contains("calls ")).count();
        eprintln!(
            "lua fuzz seed {seed}: {} host calls, {said} summary line(s), {} script errors",
            host.calls().len(),
            q.errors().len()
        );
    }
    let _ = std::panic::take_hook();
    PANICS.with(|p| {
        let mut v = p.borrow().clone();
        v.sort();
        v.dedup();
        failures.extend(v);
    });
    failures.dedup();
    assert!(failures.is_empty(), "{failures:#?}");
}
