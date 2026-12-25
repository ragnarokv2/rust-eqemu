//! Quest dispatch (zone/quest_parser_collection.cpp's callers: the EventNPC / EventPlayer call
//! sites of client.cpp, client_packet.cpp, entity.cpp, attack.cpp and QuestManager::Process).
//!
//! `eq-quest-lua`'s engine is single threaded and not `Send` (a LuaJIT state behind `Rc`), but the
//! zone `Server` runs on a multi-threaded runtime. The engine therefore lives on its own thread
//! (one per booted zone) and the zone talks to it by value: each event is sent with a snapshot of
//! the entities it names (the rest of the zone is handed over, once, when a script looks further:
//! `ThreadHost::fill`), the thread runs the scripts and answers with the event's return
//! value and the list of things the script did to the zone (`Action`), which the zone then
//! applies. Scripts never see the live entity list, so a script cannot invalidate a borrow, and a
//! Lua error (or a panic) cannot take the zone down.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eq_quest_lua::{CORPSE_VAR, QuestEngine, QuestHost, QuestPaths, ScriptCommand, ScriptSetting};
pub use eq_quest_lua::{
    EntKind, EntRef, Event, HostAction, ItemInfo, MobInfo, SummonItem, TradeData,
};

use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::{Server, log};

mod events;
mod host;

/// Mob::GetCleanName / CleanMobName: `_` becomes a space, letters and backticks stay, the rest goes.
pub fn clean_mob_name(name: &str) -> String {
    name.chars()
        .filter_map(|c| match c {
            '_' => Some(' '),
            c if c.is_ascii_alphabetic() || c == '`' => Some(c),
            _ => None,
        })
        .collect()
}

/// What a script may read about one entity (taken when the event is sent).
pub type EntInfo = MobInfo;

pub type Snapshot = HashMap<u32, EntInfo>;

/// What a script did to the zone; applied by the zone after the event returns.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Say(u32, String),
    Shout(u32, String),
    Emote(u32, String),
    Message(u32, u32, String),
    AddExp(u32, u32),
    Summon(u32, SummonItem),
    /// everything else a script can ask for (applied by `quest_flush`)
    Do(HostAction),
    TaskSelector {
        client_id: u32,
        mob_id: u32,
        tasks: Vec<u32>,
        ignore_cooldown: bool,
    },
    AssignTask {
        client_id: u32,
        mob_id: u32,
        task_id: u32,
        enforce_level_requirement: bool,
    },
    /// a say to an NPC: (client, NPC type, NPC entity) for the task speak-with activities
    SpeakWith(u32, u32, u16),
    /// a write to the zone's entity or zone variables
    Var(VarWrite),
    /// An expedition change whose rows the script thread wrote: the zone's half, with the dz as it was before and
    /// the lockout written.
    DzWritten(Box<DzWrite>),
    /// Lockout rows the script thread wrote for these characters: their clients here get the timers.
    DzLockoutRows(Vec<u32>),
    /// a queued line whose speaker left before the flush: (id, clean name, position) and the line
    #[allow(clippy::type_complexity)]
    Left(Box<((u16, String, [f32; 3]), Action, Vec<u16>)>),
}

type DzWrite = (
    crate::dz_db::Dz,
    eq_quest_lua::DzOpKind,
    Option<crate::dz_db::DzLockout>,
);

/// A script's write to `quest_prox.npc_vars` / `zone_vars` (None deletes).
#[derive(Clone, Debug, PartialEq)]
pub enum VarWrite {
    Entity(u16, String, Option<String>),
    EntityClear(u16),
    Zone(String, Option<String>),
    ZoneClear,
}

/// What the running script wrote so far: reads in the same event see it before the zone applies it.
#[derive(Default)]
struct VarOverlay {
    entity: HashMap<(u16, String), Option<String>>,
    entity_cleared: std::collections::HashSet<u16>,
    zone: HashMap<String, Option<String>>,
    zone_cleared: bool,
    /// the queued `ModifyNPCStat` calls (entity id, stat, value), applied around every read (`Server::with_stats`)
    stats: Vec<(u16, String, String)>,
}

impl Action {
    /// The zone does this one while the script runs (`ThreadHost::push`): chat, the variable writes and the mob
    /// operations that are not async (`quest_api::mob_op_is_sync`).
    fn runs_now(&self) -> bool {
        match self {
            Action::Say(..)
            | Action::Shout(..)
            | Action::Emote(..)
            | Action::Message(..)
            | Action::Var(_) => true,
            Action::Do(HostAction::MobOp { op, .. }) => crate::quest_api::mob_op_is_sync(op),
            // (`Server::quest_now_ok` looks at the mob: an NPC with a hit point event armed, or a client's level, waits)
            Action::Do(
                HostAction::SetHp { .. }
                | HostAction::SetLevel { .. }
                | HostAction::Teleport { .. },
            ) => true,
            _ => false,
        }
    }

    fn is_chat(&self) -> bool {
        matches!(
            self,
            Action::Say(..)
                | Action::Shout(..)
                | Action::Emote(..)
                | Action::Message(..)
                | Action::Left(..)
        )
    }

    /// The client whose tasks a queued action changes.
    fn task_client(&self) -> Option<u32> {
        match self {
            Action::AssignTask { client_id, .. } => Some(*client_id),
            Action::Do(HostAction::TaskActivity { client, .. }) => Some(*client),
            Action::Do(HostAction::MobOp {
                id,
                op: eq_quest_lua::MobOp::Set { key, .. },
            }) if matches!(
                *key,
                "CompleteTask" | "FailTask" | "ResetTaskActivity" | "UncompleteTask"
            ) =>
            {
                Some(*id)
            }
            _ => None,
        }
    }

    /// The entities whose state this action changes: the script reads them again after it ran.
    fn touched(&self) -> Vec<u32> {
        match self {
            Action::Do(
                HostAction::MobOp { id, .. }
                | HostAction::SetHp { id, .. }
                | HostAction::SetLevel { id, .. }
                | HostAction::Teleport { id, .. },
            ) => vec![*id],
            _ => vec![],
        }
    }

    /// A queued action that works on this client (it must not outlive the client's entity id).
    pub fn names_client(&self, id: u32) -> bool {
        match self {
            Action::AddExp(c, _) | Action::Summon(c, _) | Action::SpeakWith(c, ..) => *c == id,
            Action::TaskSelector { client_id, .. } | Action::AssignTask { client_id, .. } => {
                *client_id == id
            }
            _ => false,
        }
    }
}

pub(crate) struct Reply {
    pub(crate) ret: i32,
    pub(crate) actions: Vec<Action>,
}

/// What the engine thread sends back while an event runs: a question for the zone (read the live
/// zone; the zone thread answers it while it waits), then the event's result.
enum Back {
    Ask(Box<dyn FnOnce(&mut Server) + Send>),
    Done(Reply),
}

enum Req {
    NpcLootZone {
        npc: u32,
        init: Option<EntRef>,
        data: String,
        item: eq_quest_lua::ItemInfo,
        corpse: EntRef,
        snap: Snapshot,
        reply: Sender<Back>,
    },
    NpcLoot {
        npc: u32,
        item: eq_quest_lua::ItemInfo,
        augments: [u32; 6],
        snap: Snapshot,
        reply: Sender<Back>,
    },
    Npc {
        event: Event,
        npc: u32,
        init: Option<EntRef>,
        data: String,
        extra_data: u32,
        extra: Vec<EntRef>,
        trade: Option<TradeData>,
        snap: Snapshot,
        reply: Sender<Back>,
    },
    /// `EventBot`: the NPC events of a bot go to `bot.lua` / `global_bot.lua`
    Bot {
        event: Event,
        npc: u32,
        init: Option<EntRef>,
        data: String,
        extra_data: u32,
        extra: Vec<EntRef>,
        items: Vec<Option<ItemInfo>>,
        snap: Snapshot,
        reply: Sender<Back>,
    },
    /// `EventMerc`: the NPC events of a merc go to `merc.lua` / `global_merc.lua`
    Merc {
        event: Event,
        npc: u32,
        init: Option<EntRef>,
        data: String,
        extra_data: u32,
        extra: Vec<EntRef>,
        snap: Snapshot,
        reply: Sender<Back>,
    },
    Player {
        event: Event,
        client: u32,
        data: String,
        extra_data: u32,
        item: Option<ItemInfo>,
        other: Option<EntRef>,
        /// the item and the augment of an augment event
        extra_items: Vec<ItemInfo>,
        snap: Snapshot,
        reply: Sender<Back>,
    },
    Timers {
        snap: Snapshot,
        reply: Sender<Back>,
    },
    /// `PathManager::GetLuaModsPath()`: load the Lua mods of this directory
    SetMods(Option<PathBuf>),
    /// `LuaParser::<hook>` of the Lua mods; what they made of it goes to `out`
    ModHook {
        hook: &'static str,
        e: Vec<(&'static str, eq_quest_lua::ModVal)>,
        out: Arc<Mutex<eq_quest_lua::ModOut>>,
        snap: Snapshot,
        reply: Sender<Back>,
    },
    /// QuestParserCollection::SpellHasQuestSub (no snapshot needed)
    SpellHasSub(u32, Event, Sender<bool>),
    /// the snapshot holds an NPC of the type (its script is found by the type's name)
    NpcHasSub(u32, Event, Snapshot, Sender<bool>),
    /// QuestParserCollection::EventSpell
    Spell {
        event: Event,
        target: EntRef,
        spell_id: u32,
        data: String,
        snap: Snapshot,
        reply: Sender<Back>,
    },
    /// QuestParserCollection::ZoneHasQuestSub
    ZoneHasSub(Event, Sender<bool>),
    /// QuestParserCollection::PlayerHasQuestSub
    PlayerHasSub(Event, Sender<(bool, Vec<PathBuf>)>),
    BotHasSub(Event, Sender<bool>),
    /// QuestParserCollection::EventZone
    Zone {
        event: Event,
        data: String,
        extra_data: u32,
        args: eq_quest_lua::ZoneArgs,
        snap: Snapshot,
        reply: Sender<Back>,
    },
    /// QuestParserCollection::ItemHasQuestSub (item id, script name)
    ItemHasSub(u32, String, Event, Sender<bool>),
    /// QuestParserCollection::EventItem; the item's scale factor afterwards goes to `exp_out`
    Item {
        event: Event,
        client: EntRef,
        item: ItemInfo,
        script: String,
        data: String,
        extra_data: u32,
        exp: u32,
        mob: Option<EntRef>,
        /// the other item of an augment event
        extra_items: Vec<ItemInfo>,
        exp_out: std::sync::Arc<std::sync::atomic::AtomicU32>,
        snap: Snapshot,
        reply: Sender<Back>,
    },
    StopTimers(u32),
    /// a client's old and new entity id (its death)
    RekeyClient(u32, u32),
    /// load the scripts of these NPC types; the load errors come back
    Check(Vec<u32>, Sender<Vec<String>>),
    /// Hot reload: a fresh Lua state (timers kept unless `reset_timers`); the load errors come back
    Reload(bool, Sender<Vec<String>>, Sender<Back>),
    /// Hot reload of one script file; the load errors come back
    ReloadFile(PathBuf, Sender<Vec<String>>),
    /// poll the loaded script files and reload the ones that changed
    Watch(bool),
    /// Hot reload of content: the rules and the valid spell ids the scripts read
    SetContent(HashMap<String, String>, Vec<bool>),
    /// every `Mod:` rule value
    SetModValues(std::collections::BTreeMap<String, String>),
    /// `is_zone_loaded`
    SetLoaded(bool),
    /// `ZoneHooks::lua_own_event_names`
    SetOwnEventNames(bool),
}

/// Zone side of the engine thread. Dropping it stops the thread.
pub struct Quests {
    instance_slot: crate::quest_instances::InstanceSlot,
    tx: Mutex<Sender<Req>>,
    has_timers: Arc<AtomicBool>,
    /// when the next quest timer is due, in ms on the script thread's clock (`start`), as the
    /// engine last reported it; u64::MAX without timers
    next_timer: Arc<AtomicU64>,
    /// the script thread's clock (`QuestHost::now_ms` counts from it)
    start: Instant,
    /// the zone's doors by `GetDoorID`, refreshed with every snapshot (`Lua_Door` reads them)
    pub(crate) doors: Arc<Mutex<HashMap<u32, eq_quest_lua::DoorInfo>>>,
    /// the zone's EQ clock (hour << 8 | minute), refreshed with every snapshot
    pub(crate) clock: Arc<std::sync::atomic::AtomicU32>,
    dead: AtomicBool,
    /// `HasQuestSub` by NPC type and event, `ZoneHasQuestSub` and `PlayerHasQuestSub` by event id, as
    /// last answered; forgotten when the engine reports a change (`sync_subs`)
    npc_subs: Mutex<HashMap<(u32, i32), bool>>,
    zone_subs: Mutex<HashMap<i32, bool>>,
    player_subs: Mutex<HashMap<i32, bool>>,
    /// the player scripts that were not there at the last `player_has_sub`
    player_missing: Mutex<Vec<PathBuf>>,
    /// the engine's count of handler changes, and the count the three maps above belong to
    changes: Arc<AtomicU64>,
    seen_changes: AtomicU64,
    /// the script directories, and per event name whether some script mentions it (see `event_mentioned`)
    script_dirs: Vec<PathBuf>,
    mentions: Mutex<HashMap<String, bool>>,
    /// the hooks the loaded Lua mods define (`LuaMod::Init`), as the engine last reported them
    mod_hooks: Arc<Mutex<std::collections::HashSet<String>>>,
    /// the formulas' way to the mods (see [`ModBridge`])
    bridge: Arc<ModBridge>,
    /// the `#commands` scripts registered, as the engine last reported them
    commands: Arc<Mutex<Vec<ScriptCommand>>>,
    /// The scripts' `Mod:` settings, the same way.
    settings: Arc<Mutex<Vec<ScriptSetting>>>,
}

/// In the set of the mods' hooks when a mod did not load.
const BROKEN_MODS: &str = "!broken";

/// The Lua mods' hooks for the formulas (`eq_formulas::mods::ModHooks`): the formulas run without the
/// server at hand, so the event's mobs are what the formula `Mob` holds (shortcut: level, class, race, gender,
/// hit points, mana; a script's reads beyond that find nothing) and the script's actions wait for the next
/// `quest_flush`. Skipped while an event of the script thread is running (it is waiting on the zone); the
/// maximum hit points and mana then are the mod's last answer for that entity. So are they while the hook
/// fails, a mod that had it does not load (`!GetMaxHP` in the set), or a mod does not load and no other defines
/// it: a typo and `#reload quest` must not cut anyone's hit points.
pub(crate) struct ModBridge {
    tx: Mutex<Sender<Req>>,
    hooks: Arc<Mutex<std::collections::HashSet<String>>>,
    busy: Arc<AtomicBool>,
    pending: Mutex<Vec<Action>>,
    last_max: Mutex<HashMap<(&'static str, u16), eq_formulas::mods::ModCall>>,
}

impl ModBridge {
    /// The entity left the zone: a later one with its id is not given its maximum.
    fn forget(&self, id: u16) {
        if let Ok(mut m) = self.last_max.lock() {
            m.retain(|k, _| k.1 != id);
        }
    }

    /// A client's new id at its death takes the answers along.
    fn rekey(&self, old: u16, new: u16) {
        if let Ok(mut m) = self.last_max.lock() {
            for hook in ["GetMaxHP", "GetMaxMana"] {
                if let Some(v) = m.remove(&(hook, old)) {
                    m.insert((hook, new), v);
                }
            }
        }
    }
}

#[cfg(test)]
impl ModBridge {
    /// As while an event of the script thread is running.
    pub(crate) fn set_busy(&self, busy: bool) {
        self.busy.store(busy, Ordering::Relaxed);
    }
}

fn formula_ent(m: &eq_formulas::Mob) -> EntInfo {
    EntInfo {
        kind: Some(if m.is_client {
            EntKind::Client
        } else {
            EntKind::Npc
        }),
        hp: m.current_hp,
        max_hp: m.max_hp,
        level: i32::from(m.level),
        race: m.race,
        class: m.class,
        gender: m.gender,
        ..Default::default()
    }
}

impl eq_formulas::mods::ModHooks for ModBridge {
    fn has(&self, hook: &'static str) -> bool {
        self.hooks.lock().is_ok_and(|h| h.contains(hook))
    }

    fn call(
        &self,
        hook: &'static str,
        mobs: &[(&'static str, &eq_formulas::Mob)],
        nums: &[(&'static str, f64)],
        flags: &[(&'static str, bool)],
        hit: Option<&mut eq_formulas::combat::DamageHitInfo>,
    ) -> Option<eq_formulas::mods::ModCall> {
        use eq_quest_lua::ModVal;
        // the stock maximum would cut what a mod gives above it, so the last answer stands
        let kept = matches!(hook, "GetMaxHP" | "GetMaxMana")
            .then(|| Some((hook, mobs.first()?.1.entity_id)))
            .flatten();
        let last = || self.last_max.lock().ok()?.get(&kept?).cloned();
        {
            let hooks = self.hooks.lock().ok()?;
            // a mod that had this maximum is missing: what the others say is not the whole answer
            if kept.is_some()
                && hooks.contains(BROKEN_MODS)
                && hooks.contains(&format!("!{hook}"))
                && let Some(l) = last()
            {
                return Some(l);
            }
            if !hooks.contains(hook) {
                if hooks.contains(BROKEN_MODS) {
                    return last();
                }
                // the mod is gone for good: so is its answer
                if let Some(k) = kept {
                    self.last_max.lock().ok()?.remove(&k);
                }
                return None;
            }
        }
        if self.busy.load(Ordering::Relaxed) {
            return last();
        }
        let mut snap = Snapshot::new();
        let mut e: Vec<(&'static str, ModVal)> = vec![];
        for (k, m) in mobs {
            let r = EntRef {
                id: u32::from(m.entity_id),
                kind: if m.is_client {
                    EntKind::Client
                } else {
                    EntKind::Npc
                },
            };
            snap.insert(r.id, formula_ent(m));
            e.push((k, ModVal::Mob(r)));
        }
        e.extend(nums.iter().map(|&(k, n)| (k, ModVal::Num(n))));
        e.extend(flags.iter().map(|&(k, b)| (k, ModVal::Bool(b))));
        // PutDamageHitInfo (and GetDamageHitInfo below)
        if let Some(h) = &hit {
            e.push((
                "hit",
                ModVal::Table(vec![
                    ("base_damage".into(), h.base_damage as f64),
                    ("min_damage".into(), h.min_damage as f64),
                    ("damage_done".into(), h.damage_done as f64),
                    ("offense".into(), f64::from(h.offense)),
                    ("tohit".into(), f64::from(h.tohit)),
                    ("hand".into(), f64::from(h.hand)),
                    ("skill".into(), h.skill as f64),
                ]),
            ));
        }
        let out = Arc::new(Mutex::new(eq_quest_lua::ModOut::default()));
        let (rtx, rrx) = channel();
        let req = Req::ModHook {
            hook,
            e,
            out: out.clone(),
            snap,
            reply: rtx,
        };
        self.tx.lock().ok()?.send(req).ok()?;
        // the zone cannot answer the script's questions here: they go unanswered
        let actions = loop {
            match rrx.recv().ok()? {
                Back::Done(r) => break r.actions,
                Back::Ask(_) => {}
            }
        };
        if let Ok(mut p) = self.pending.lock() {
            p.extend(actions);
        }
        let o = out.lock().ok()?.clone();
        if let Some(h) = hit {
            let f = |k: &str| o.field("hit", k);
            h.base_damage = f("base_damage").map_or(h.base_damage, |v| v as i64);
            h.min_damage = f("min_damage").map_or(h.min_damage, |v| v as i64);
            h.damage_done = f("damage_done").map_or(h.damage_done, |v| v as i64);
            h.offense = f("offense").map_or(h.offense, |v| v as i32);
            h.tohit = f("tohit").map_or(h.tohit, |v| v as i32);
            h.hand = f("hand").map_or(h.hand, |v| v as i32);
            h.skill = f("skill").map_or(h.skill, |v| v as usize);
        }
        let call = eq_formulas::mods::ModCall {
            ignore_default: o.ignore_default,
            ret: o.num(),
            flag: o.flag(),
        };
        if o.failed && kept.is_some() {
            return last().or(Some(call));
        }
        if let Some(k) = kept {
            self.last_max.lock().ok()?.insert(k, call.clone());
        }
        Some(call)
    }
}

/// The `QuestHost` the engine thread uses: reads come from the snapshot of the event being run,
/// writes are queued as `Action`s.
/// The gated list of a script's `GetLearnableDisciplines` / `GetScribeableSpells`: the entity, the packed
/// levels and kind, when it was made, the ids.
struct LearnCache {
    id: u32,
    packed: u32,
    at: Instant,
    ids: Vec<u16>,
}

struct ThreadHost {
    zone: String,
    version: u32,
    start: Instant,
    valid_spells: RefCell<Vec<bool>>,
    /// the entities of the running event read so far: the ones the event names, sent with it,
    /// and, once a script looks further, the whole zone (`fill`). Behind `Rc`, so a script
    /// call on an entity shares the record instead of copying it.
    cur: RefCell<HashMap<u32, Rc<EntInfo>>>,
    /// `cur` holds every entity of the zone (or there is no zone thread to ask for the rest)
    complete: Cell<bool>,
    actions: RefCell<Vec<Action>>,
    rules: RefCell<HashMap<String, String>>,
    overlay: RefCell<VarOverlay>,
    /// by client id, the task state the running event's queued changes will leave
    task_views: RefCell<HashMap<u32, Box<crate::tasks::ClientTaskState>>>,
    zone_ids: (u32, u32, String),
    instances: crate::quest_instances::InstanceBackend,
    /// the last gated learn list (script id, packed levels, when, ids)
    learn_cache: RefCell<Option<LearnCache>>,
    /// `Mob::SetEntityVariable` values by (entity id, name); dropped with the mob
    pub(crate) doors: Arc<Mutex<HashMap<u32, eq_quest_lua::DoorInfo>>>,
    clock: Arc<std::sync::atomic::AtomicU32>,
    /// where the running event's questions to the zone go (None outside an event)
    back: RefCell<Option<Sender<Back>>>,
    metrics: Option<Arc<crate::metrics::ZoneMetrics>>,
    /// the zone is still in its boot: `is_zone_loaded` is false
    booting: Cell<bool>,
    /// bumped by `QuestHost::handlers_changed`
    changes: Arc<AtomicU64>,
}

/// Whether a `.lua` file under `dir` contains one of `names`.
fn scan_scripts(dir: &std::path::Path, names: &[&str], depth: u32) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        let p = e.path();
        if p.is_dir() {
            depth < 6 && scan_scripts(&p, names, depth + 1)
        } else {
            p.extension().is_some_and(|x| x == "lua")
                && std::fs::read_to_string(&p).is_ok_and(|s| names.iter().any(|n| s.contains(n)))
        }
    })
}

/// What the engine thread publishes for the zone thread to read without asking it.
struct Published {
    mod_hooks: Arc<Mutex<std::collections::HashSet<String>>>,
    commands: Arc<Mutex<Vec<ScriptCommand>>>,
    settings: Arc<Mutex<Vec<ScriptSetting>>>,
}

/// The `#` commands a script cannot take (ADR 0006).
pub fn server_commands() -> std::collections::HashSet<String> {
    let server = crate::gmcmd_table::COMMANDS.iter().map(|c| c.0);
    server.chain(["bot", "perf"]).map(str::to_string).collect()
}

fn engine_thread(
    rx: std::sync::mpsc::Receiver<Req>,
    host: Rc<ThreadHost>,
    paths: QuestPaths,
    has_timers: Arc<AtomicBool>,
    next_timer: Arc<AtomicU64>,
    ext: Option<eq_quest_lua::LuaExtension>,
    published: Published,
) {
    let Published {
        mod_hooks,
        commands,
        settings,
    } = published;
    let engine = QuestEngine::unloaded(host.clone(), paths, ext);
    engine.set_server_commands(server_commands());
    let note_commands = |engine: &QuestEngine| {
        if let Some((new_commands, new_settings)) = engine.changed_registrations()
            && let Ok(mut c) = commands.lock()
            && let Ok(mut s) = settings.lock()
        {
            *c = new_commands;
            *s = new_settings;
        }
    };
    // a `Mod:` row nothing declares is most likely a misspelled one: it does nothing, so say so
    let note_unknown_settings = |engine: &QuestEngine| {
        let declared = engine.script_settings();
        for name in host.rules.borrow().keys() {
            if name.starts_with("Mod:") && !declared.iter().any(|s| s.name == *name) {
                log!(
                    Quests,
                    "rule_values has {name}, which no script has registered"
                );
            }
        }
    };
    // what the zone thread reads to skip the timer pass while nothing is due
    let note_timers = |engine: &QuestEngine| {
        has_timers.store(engine.has_timers(), Ordering::Relaxed);
        next_timer.store(
            engine.next_timer_ms().unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
    };
    let note_mods = |engine: &QuestEngine| {
        if let Ok(mut m) = mod_hooks.lock() {
            *m = engine.mod_hooks().into_iter().collect();
            m.extend(engine.lost_max_hooks().iter().map(|h| format!("!{h}")));
            if engine.mods_broken() {
                m.insert(BROKEN_MODS.to_string());
            }
        }
    };
    let run = |snap: Snapshot, f: &dyn Fn(&QuestEngine) -> i32, reply: Sender<Back>| {
        *host.back.borrow_mut() = Some(reply.clone());
        host.begin(snap, false);
        let ret = f(&engine);
        *host.back.borrow_mut() = None;
        note_timers(&engine);
        note_commands(&engine);
        let actions = std::mem::take(&mut *host.actions.borrow_mut());
        host.end();
        let _ = reply.send(Back::Done(Reply { ret, actions }));
    };
    let mut watch = false;
    // the mods load after the first reload: only from then on is a missing declaration one
    let mut has_mods = false;
    let mut mtimes: HashMap<PathBuf, std::time::SystemTime> = HashMap::new();
    let mut next_poll = Instant::now();
    loop {
        // what a mod hook, which is no handler of `run`, left open on the shared connection
        host.instances.sql_end_event();
        let sql_open = crate::quest_sql::sweep(crate::quest_sql::IDLE_CLOSE);
        // the poll is on a deadline, so a busy zone (a request every tick) cannot starve it
        let req = if watch {
            let now = Instant::now();
            if now >= next_poll {
                next_poll = now + Duration::from_millis(500);
                // shortcut: only scripts already loaded are watched; a new file needs #reload quests
                for f in engine.loaded_files() {
                    let Ok(m) = std::fs::metadata(&f).and_then(|m| m.modified()) else {
                        continue;
                    };
                    if mtimes.insert(f.clone(), m).is_some_and(|old| old != m) {
                        let errs = engine.reload_file(&f);
                        note_commands(&engine);
                        eq_log::info!("[quests] hot reload: {} reloaded", f.display());
                        for e in errs {
                            log!(Quests, "Hot reload error: {}", e.trim());
                        }
                    }
                }
            }
            match rx.recv_timeout(next_poll.saturating_duration_since(Instant::now())) {
                Ok(r) => r,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        } else if sql_open {
            // wake up to close a script's idle connection
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(r) => r,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        } else {
            match rx.recv() {
                Ok(r) => r,
                Err(_) => break,
            }
        };
        match req {
            Req::Reload(reset, errors, reply) => {
                mtimes.clear();
                // as an event: the init scripts ask the zone, which does what they ask while they run
                run(
                    Snapshot::new(),
                    &|q| {
                        q.reload_quests(reset);
                        note_mods(q);
                        let _ = errors.send(q.errors());
                        0
                    },
                    reply,
                );
                if has_mods {
                    note_unknown_settings(&engine);
                }
            }
            Req::SetMods(dir) => {
                has_mods = dir.is_some();
                engine.set_mods_dir(dir);
                note_mods(&engine);
                note_commands(&engine);
                note_unknown_settings(&engine);
            }
            Req::ModHook {
                hook,
                e,
                out,
                snap,
                reply,
            } => run(
                snap,
                &|q| {
                    let r = q.mod_hook(hook, &e);
                    if let Ok(mut o) = out.lock() {
                        *o = r;
                    }
                    0
                },
                reply,
            ),
            Req::ReloadFile(f, reply) => {
                let errors = engine.reload_file(&f);
                note_commands(&engine);
                let _ = reply.send(errors);
            }
            Req::SetLoaded(loaded) => host.booting.set(!loaded),
            Req::SetOwnEventNames(on) => engine.set_own_event_names(on),
            Req::SetContent(rules, valid_spells) => {
                *host.rules.borrow_mut() = rules;
                *host.valid_spells.borrow_mut() = valid_spells;
            }
            Req::SetModValues(values) => {
                let mut rules = host.rules.borrow_mut();
                rules.retain(|name, _| !name.starts_with("Mod:"));
                rules.extend(values);
            }
            Req::Watch(on) => {
                watch = on;
                if on {
                    eq_log::info!("[quests] script watcher on");
                }
            }
            Req::NpcLootZone {
                npc,
                init,
                data,
                item,
                corpse,
                snap,
                reply,
            } => run(
                snap,
                &|e| e.event_npc_loot_zone(npc, init, &data, &item, corpse),
                reply,
            ),
            Req::NpcLoot {
                npc,
                item,
                augments,
                snap,
                reply,
            } => run(
                snap,
                &|e| e.event_npc_loot_added(npc, &item, augments),
                reply,
            ),
            Req::Npc {
                event,
                npc,
                init,
                data,
                extra_data,
                extra,
                trade,
                snap,
                reply,
            } => run(
                snap,
                &|e| match (&trade, init) {
                    (Some(t), Some(from)) if event == Event::Trade => {
                        e.event_npc_trade(npc, from, t)
                    }
                    _ => e.event_npc(event, npc, init, &data, extra_data, &extra),
                },
                reply,
            ),
            Req::Bot {
                event,
                npc,
                init,
                data,
                extra_data,
                extra,
                items,
                snap,
                reply,
            } => run(
                snap,
                &|e| {
                    if e.bot_has_sub(event) {
                        e.event_bot(event, npc, init, &data, extra_data, &extra, items.clone())
                    } else {
                        0
                    }
                },
                reply,
            ),
            Req::Merc {
                event,
                npc,
                init,
                data,
                extra_data,
                extra,
                snap,
                reply,
            } => run(
                snap,
                &|e| {
                    if e.merc_has_sub(event) {
                        e.event_merc(event, npc, init, &data, extra_data, &extra)
                    } else {
                        0
                    }
                },
                reply,
            ),
            Req::Player {
                event,
                client,
                data,
                extra_data,
                item,
                other,
                extra_items,
                snap,
                reply,
            } => run(
                snap,
                &|e| {
                    e.set_extra_items(extra_items.clone());
                    let r =
                        e.event_player_ex(event, client, &data, extra_data, item.as_ref(), other);
                    e.set_extra_items(vec![]);
                    r
                },
                reply,
            ),
            Req::Timers { snap, reply } => run(
                snap,
                &|e| {
                    e.process_timers();
                    0
                },
                reply,
            ),
            Req::SpellHasSub(spell_id, event, reply) => {
                let _ = reply.send(engine.spell_has_sub(spell_id, event));
            }
            Req::ZoneHasSub(event, reply) => {
                let _ = reply.send(engine.zone_has_sub(event));
            }
            Req::PlayerHasSub(event, reply) => {
                let has = engine.player_has_sub(event);
                let _ = reply.send((has, engine.missing_player_scripts()));
            }
            Req::BotHasSub(event, reply) => {
                let _ = reply.send(engine.bot_has_sub(event));
            }
            Req::Zone {
                event,
                data,
                extra_data,
                args,
                snap,
                reply,
            } => run(
                snap,
                &|e| e.event_zone(event, &data, extra_data, &args),
                reply,
            ),
            Req::ItemHasSub(id, script, event, reply) => {
                let _ = reply.send(engine.item_has_sub(id, &script, event));
            }
            Req::Item {
                event,
                client,
                item,
                script,
                data,
                extra_data,
                exp,
                mob,
                extra_items,
                exp_out,
                snap,
                reply,
            } => run(
                snap,
                &|e| {
                    e.set_extra_items(extra_items.clone());
                    let (ret, exp) = e.event_item(
                        event,
                        Some(client),
                        &item,
                        &script,
                        &data,
                        extra_data,
                        exp,
                        mob,
                    );
                    e.set_extra_items(vec![]);
                    exp_out.store(exp, Ordering::Relaxed);
                    ret
                },
                reply,
            ),
            Req::NpcHasSub(npc_type_id, event, snap, reply) => {
                host.begin(snap, true);
                let b = engine.has_quest_sub(npc_type_id, event);
                host.end();
                let _ = reply.send(b);
            }
            Req::Spell {
                event,
                target,
                spell_id,
                data,
                snap,
                reply,
            } => run(
                snap,
                &|e| e.event_spell(event, Some(target), spell_id, &data),
                reply,
            ),
            Req::Check(ids, reply) => {
                let _ = reply.send(engine.check_scripts(&ids));
            }
            Req::StopTimers(id) => {
                engine.stop_mob_timers(id);
                note_timers(&engine);
            }
            Req::RekeyClient(old, new) => engine.rekey_client(old, new),
        }
    }
}

impl Quests {
    /// True while any quest timer is set.
    #[cfg(test)]
    pub(crate) fn has_timers(&self) -> bool {
        self.has_timers.load(Ordering::Relaxed)
    }

    /// A quest timer is due (QuestManager::Process has something to fire): the engine's own
    /// test, `next <= now`, on the same clock.
    pub(crate) fn timer_due(&self) -> bool {
        self.has_timers.load(Ordering::Relaxed)
            && self.start.elapsed().as_millis() as u64 >= self.next_timer.load(Ordering::Relaxed)
    }

    fn ask_errors(&self, make: impl FnOnce(Sender<Vec<String>>) -> Req) -> Vec<String> {
        self.ask(make).unwrap_or_default()
    }

    /// True when some script file under the quest or module directories mentions `name` (an event's Lua name
    /// without `event_`: `damage_taken`): the gate of the events that fire on every hit or every target
    /// change, where the C++ asks `HasQuestSub` and a round trip to the script thread per call is too dear.
    /// Looked up once per name; a reload forgets it.
    pub(crate) fn event_mentioned(&self, name: &str) -> bool {
        if self.dead.load(Ordering::Relaxed) {
            return false;
        }
        if let Some(&b) = self
            .mentions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
        {
            return b;
        }
        // `eq.register_npc_event(Event.hate_list, ..)` names `event_hate_list` too
        let registered = name.strip_prefix("event_").map(|n| format!("Event.{n}"));
        let names: Vec<&str> = std::iter::once(name).chain(registered.as_deref()).collect();
        let b = self.script_dirs.iter().any(|d| scan_scripts(d, &names, 0));
        self.mentions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name.to_string(), b);
        b
    }

    /// Whether some quest script or a file of the mods directory (loaded or not) registers a command.
    pub(crate) fn registers_commands(&self, mods: &std::path::Path) -> bool {
        self.event_mentioned("register_command") || scan_scripts(mods, &["register_command"], 0)
    }

    /// Hot reload in the running engine thread; the load errors come back. No zone answers the init scripts
    /// (`Server::quests_load` is the zone's).
    pub fn reload(&self, reset_timers: bool) -> Vec<String> {
        self.load(None, reset_timers).0
    }

    /// `QuestParserCollection::ReloadQuests`: the load errors, and what the init scripts left to apply.
    fn load(&self, srv: Option<&mut Server>, reset_timers: bool) -> (Vec<String>, Vec<Action>) {
        self.mentions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.zone_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let (tx, rx) = channel();
        let r = self.call_on(srv, |reply| Req::Reload(reset_timers, tx, reply));
        (rx.try_recv().unwrap_or_default(), r.actions)
    }

    /// Hot reload of one script file; the load errors come back.
    pub fn reload_file(&self, file: PathBuf) -> Vec<String> {
        self.mentions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.zone_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.ask_errors(|tx| Req::ReloadFile(file, tx))
    }

    /// `ZoneHooks::lua_own_event_names`
    pub fn set_own_event_names(&self, on: bool) {
        if let Ok(t) = self.tx.lock() {
            let _ = t.send(Req::SetOwnEventNames(on));
        }
    }

    /// `is_zone_loaded`, which `Zone::Bootup` sets after `Zone::Init`: while it is false the zone's own script is not
    /// found (`GetQIByZoneQuest`), so `zone.lua` does not hear the first spawns (`global_zone.lua` does).
    pub fn set_loaded(&self, loaded: bool) {
        self.zone_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        if let Ok(t) = self.tx.lock() {
            let _ = t.send(Req::SetLoaded(loaded));
        }
    }

    /// Hot reload of content (rules, spells): the script thread reads its own copies.
    pub fn set_content(&self, rules: HashMap<String, String>, valid_spells: Vec<bool>) {
        if let Ok(t) = self.tx.lock() {
            let _ = t.send(Req::SetContent(rules, valid_spells));
        }
    }

    pub fn set_watch(&self, on: bool) {
        if let Ok(t) = self.tx.lock() {
            let _ = t.send(Req::Watch(on));
        }
    }

    /// Loads the scripts of these NPC types and returns the Lua load errors so far (the boot sweep).
    pub fn check_scripts(&self, npc_type_ids: Vec<u32>) -> Vec<String> {
        self.ask(|tx| Req::Check(npc_type_ids, tx))
            .unwrap_or_default()
    }

    /// QuestParserCollection::Init + ReloadQuests for a freshly booted zone.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        quest_dirs: Vec<PathBuf>,
        lua_module_dirs: Vec<PathBuf>,
        zone: &str,
        version: u32,
        valid_spells: Vec<bool>,
        rules: HashMap<String, String>,
        zone_ids: (u32, u32, String),
        metrics: Option<Arc<crate::metrics::ZoneMetrics>>,
    ) -> Quests {
        Self::start_with(
            quest_dirs,
            lua_module_dirs,
            zone,
            version,
            valid_spells,
            rules,
            zone_ids,
            None,
            metrics,
            None,
        )
    }

    /// [`Quests::start`] with the server fork's extra Lua (`ZoneHooks::lua_extension`)
    #[allow(clippy::too_many_arguments)]
    pub fn start_with(
        quest_dirs: Vec<PathBuf>,
        lua_module_dirs: Vec<PathBuf>,
        zone: &str,
        version: u32,
        valid_spells: Vec<bool>,
        rules: HashMap<String, String>,
        zone_ids: (u32, u32, String),
        ext: Option<eq_quest_lua::LuaExtension>,
        metrics: Option<Arc<crate::metrics::ZoneMetrics>>,
        // known before the thread starts: a script may use the database as it is loaded
        backend: Option<crate::quest_instances::InstanceCfg>,
    ) -> Quests {
        let q = Self::unloaded(
            quest_dirs,
            lua_module_dirs,
            zone,
            version,
            valid_spells,
            rules,
            zone_ids,
            ext,
            metrics,
            backend,
        );
        q.reload(false);
        q
    }

    /// The script thread with no script loaded yet.
    #[allow(clippy::too_many_arguments)]
    fn unloaded(
        quest_dirs: Vec<PathBuf>,
        lua_module_dirs: Vec<PathBuf>,
        zone: &str,
        version: u32,
        valid_spells: Vec<bool>,
        rules: HashMap<String, String>,
        zone_ids: (u32, u32, String),
        ext: Option<eq_quest_lua::LuaExtension>,
        metrics: Option<Arc<crate::metrics::ZoneMetrics>>,
        backend: Option<crate::quest_instances::InstanceCfg>,
    ) -> Quests {
        let script_dirs: Vec<PathBuf> = quest_dirs
            .iter()
            .chain(lua_module_dirs.iter())
            .cloned()
            .collect();
        let log_events = crate::api_service::zone_log_events();
        let (tx, rx) = channel();
        let instance_slot: crate::quest_instances::InstanceSlot = Arc::new(Mutex::new(backend));
        let thread_slot = instance_slot.clone();
        let doors: Arc<Mutex<HashMap<u32, eq_quest_lua::DoorInfo>>> = Arc::default();
        let thread_doors = doors.clone();
        let clock: Arc<std::sync::atomic::AtomicU32> = Arc::default();
        let thread_clock = clock.clone();
        let has_timers = Arc::new(AtomicBool::new(false));
        let ht = has_timers.clone();
        let next_timer = Arc::new(AtomicU64::new(u64::MAX));
        let nt = next_timer.clone();
        let mod_hooks: Arc<Mutex<std::collections::HashSet<String>>> = Arc::default();
        let commands: Arc<Mutex<Vec<ScriptCommand>>> = Arc::default();
        let settings: Arc<Mutex<Vec<ScriptSetting>>> = Arc::default();
        let published = Published {
            mod_hooks: mod_hooks.clone(),
            commands: commands.clone(),
            settings: settings.clone(),
        };
        let changes: Arc<AtomicU64> = Arc::default();
        let thread_changes = changes.clone();
        let bridge = Arc::new(ModBridge {
            tx: Mutex::new(tx.clone()),
            hooks: mod_hooks.clone(),
            busy: Arc::default(),
            pending: Mutex::default(),
            last_max: Mutex::default(),
        });
        let start = Instant::now();
        let zone = zone.to_string();
        let log_scope = eq_log::instance().thread_scope();
        let spawned = std::thread::Builder::new()
            .name("quests".into())
            .spawn(move || {
                // in `rust-server` a script's error is this zone's: its name, its file and its GMs only
                eq_log::instance().join_thread_scope(log_scope);
                let host = Rc::new(ThreadHost {
                    zone,
                    version,
                    start,
                    valid_spells: RefCell::new(valid_spells),
                    cur: RefCell::new(HashMap::new()),
                    complete: Cell::new(true),
                    actions: RefCell::new(vec![]),
                    rules: RefCell::new(rules),
                    overlay: RefCell::new(VarOverlay::default()),
                    task_views: Default::default(),
                    zone_ids,
                    instances: crate::quest_instances::InstanceBackend::new(thread_slot),
                    learn_cache: RefCell::new(None),
                    doors: thread_doors,
                    clock: thread_clock,
                    back: RefCell::new(None),
                    metrics,
                    booting: Cell::new(false),
                    changes: thread_changes,
                });
                // the zone's websocket subscribers get this thread's lines too
                crate::api_service::join_zone_log_events(log_events);
                engine_thread(
                    rx,
                    host,
                    QuestPaths {
                        quest_dirs,
                        lua_module_dirs,
                    },
                    ht,
                    nt,
                    ext,
                    published,
                );
            });
        let q = Quests {
            instance_slot,
            tx: Mutex::new(tx),
            has_timers,
            next_timer,
            start,
            doors,
            clock,
            dead: AtomicBool::new(false),
            npc_subs: Mutex::new(HashMap::new()),
            zone_subs: Mutex::new(HashMap::new()),
            player_subs: Mutex::new(HashMap::new()),
            player_missing: Mutex::default(),
            changes,
            seen_changes: AtomicU64::new(0),
            script_dirs: script_dirs.clone(),
            mentions: Mutex::new(HashMap::new()),
            mod_hooks,
            bridge,
            commands,
            settings,
        };
        if let Err(e) = spawned {
            log!(Error, "Quests: could not start the script thread: {e}");
            q.dead.store(true, Ordering::Relaxed);
        }
        q
    }

    /// The Lua mods of `dir` (`<server>/mods`): they load now and with every reload.
    pub fn set_mods_dir(&self, dir: Option<PathBuf>) {
        if let Ok(t) = self.tx.lock() {
            let _ = t.send(Req::SetMods(dir));
        }
    }

    /// The formulas' bridge to the mods (for `eq_formulas::Rules::mods`).
    pub(crate) fn mod_bridge(&self) -> Arc<ModBridge> {
        self.bridge.clone()
    }

    /// The actions of the mods' scripts the formulas ran since the last call.
    pub(crate) fn take_mod_actions(&self) -> Vec<Action> {
        self.bridge
            .pending
            .lock()
            .map(|mut p| std::mem::take(&mut *p))
            .unwrap_or_default()
    }

    /// Whether some loaded Lua mod defines `hook`.
    pub(crate) fn has_mod_hook(&self, hook: &str) -> bool {
        self.mod_hooks.lock().is_ok_and(|m| m.contains(hook))
    }

    /// The `Mod:` settings the loaded scripts declared.
    pub(crate) fn script_settings(&self) -> Vec<ScriptSetting> {
        self.settings.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Whether some loaded script declared a setting.
    pub(crate) fn has_settings(&self) -> bool {
        self.settings.lock().is_ok_and(|s| !s.is_empty())
    }

    /// `#rules` changed settings: the script thread's copy of the `Mod:` values follows.
    pub(crate) fn set_mod_values(&self, values: std::collections::BTreeMap<String, String>) {
        if let Ok(t) = self.tx.lock()
            && t.send(Req::SetModValues(values)).is_err()
        {
            crate::log!(
                Error,
                "No script thread: the Mod: settings stay as they were"
            );
        }
    }

    /// The `#commands` the loaded scripts registered.
    pub(crate) fn script_commands(&self) -> Vec<ScriptCommand> {
        self.commands.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// Whether `data` ("#name args") names a script's command.
    fn is_script_command(&self, data: &str) -> bool {
        let name = data.split_whitespace().next().and_then(|n| n.get(1..));
        self.commands
            .lock()
            .is_ok_and(|c| c.iter().any(|c| Some(c.name.as_str()) == name))
    }

    /// Where the instance functions of scripts reach the database (set once the zone has its db).
    pub fn set_instance_backend(&self, cfg: crate::quest_instances::InstanceCfg) {
        *self.instance_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(cfg);
    }

    /// The script thread panicked (or never started): no script runs until the zone restarts.
    pub(crate) fn dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    /// The script thread does not take a request or answer one: it panicked.
    fn lost(&self) {
        if !self.dead.swap(true, Ordering::Relaxed) {
            log!(
                Error,
                "Quests: the script thread died; quests are off until the zone restarts"
            );
        }
    }

    /// One question to the script thread and its answer; None (and `dead` from then on) without one.
    fn ask<T>(&self, make: impl FnOnce(Sender<T>) -> Req) -> Option<T> {
        let (tx, rx) = channel();
        let sent = self.tx.lock().map(|t| t.send(make(tx)).is_ok());
        let answer = matches!(sent, Ok(true)).then(|| rx.recv().ok()).flatten();
        if answer.is_none() {
            self.lost();
        }
        answer
    }

    #[cfg(test)]
    fn call(&self, make: impl FnOnce(Sender<Back>) -> Req) -> Reply {
        self.call_on(None, make)
    }

    /// Sends one event and waits for its result, answering the script thread's questions about the
    /// zone (`ThreadHost::ask`) from `srv` meanwhile (without one they get no answer).
    fn call_on(&self, srv: Option<&mut Server>, make: impl FnOnce(Sender<Back>) -> Req) -> Reply {
        let none = Reply {
            ret: 0,
            actions: vec![],
        };
        if self.dead.load(Ordering::Relaxed) {
            return none;
        }
        let (rtx, rrx) = channel();
        let sent = self.tx.lock().map(|t| t.send(make(rtx)).is_ok());
        if !matches!(sent, Ok(true)) {
            self.lost();
            return none;
        }
        // the formulas' mod hooks wait while the script thread waits on the zone
        self.bridge.busy.store(true, Ordering::Relaxed);
        let r = self.call_on_wait(srv, rrx);
        self.bridge.busy.store(false, Ordering::Relaxed);
        r
    }

    fn call_on_wait(
        &self,
        mut srv: Option<&mut Server>,
        rrx: std::sync::mpsc::Receiver<Back>,
    ) -> Reply {
        let none = Reply {
            ret: 0,
            actions: vec![],
        };
        loop {
            match rrx.recv() {
                Ok(Back::Done(r)) => return r,
                Ok(Back::Ask(f)) => {
                    if let Some(s) = srv.as_deref_mut() {
                        f(s);
                    }
                }
                Err(_) => {
                    // the thread panicked while running a script: no more quests this zone
                    self.lost();
                    return none;
                }
            }
        }
    }

    /// `parse->HasQuestSub(npc_type_id, EVENT_TICK)`, remembered per NPC type.
    pub(crate) fn npc_has_tick(&self, npc_type_id: u32, snap: impl FnOnce() -> Snapshot) -> bool {
        self.npc_has_sub_cached(npc_type_id, Event::Tick, snap)
    }

    /// `HasQuestSub(npc_type_id, event)`, remembered per NPC type and event
    pub(crate) fn npc_has_sub_cached(
        &self,
        npc_type_id: u32,
        event: Event,
        snap: impl FnOnce() -> Snapshot,
    ) -> bool {
        if self.dead.load(Ordering::Relaxed) {
            return false;
        }
        if let Some(b) = self.cached_npc_sub(npc_type_id, event) {
            return b;
        }
        let b = self
            .ask(|tx| Req::NpcHasSub(npc_type_id, event, snap(), tx))
            .unwrap_or(false);
        self.npc_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((npc_type_id, event.id()), b);
        b
    }

    /// Forgets the answers about handlers once one may have appeared.
    fn sync_subs(&self) {
        let now = self.changes.load(Ordering::Acquire);
        if self.seen_changes.swap(now, Ordering::Relaxed) != now {
            self.npc_subs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            self.zone_subs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            self.player_subs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
        }
    }

    /// The remembered `HasQuestSub` answer, if there is a current one.
    fn cached_npc_sub(&self, npc_type_id: u32, event: Event) -> Option<bool> {
        self.sync_subs();
        self.npc_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(npc_type_id, event.id()))
            .copied()
    }

    /// The remembered `PlayerHasQuestSub` answer, if there is a current one.
    fn cached_player_sub(&self, event: Event) -> Option<bool> {
        self.sync_subs();
        let b = self
            .player_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&event.id())
            .copied();
        // a "no" does not hold once a player script has been added (stat calls, as upstream's look)
        let added = b == Some(false)
            && self
                .player_missing
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|p| p.exists());
        b.filter(|_| !added)
    }

    /// Remembers `player_has_sub(event)`. Asked after the event ran, so the scripts load in an event.
    fn learn_player_sub(&self, event: Event) {
        if self.cached_player_sub(event).is_some() {
            return;
        }
        let b = self.player_has_sub(event);
        self.player_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(event.id(), b);
    }

    /// `parse->HasQuestSub(npc_type_id, EVENT_TRADE)`: asked per hand-in (rare), not remembered.
    pub(crate) fn npc_has_trade(&self, npc_type_id: u32, snap: Snapshot) -> bool {
        if self.dead.load(Ordering::Relaxed) {
            return false;
        }
        self.ask(|tx| Req::NpcHasSub(npc_type_id, Event::Trade, snap, tx))
            .unwrap_or(false)
    }

    /// `ZoneHasQuestSub` (the zone script is loaded on first use), remembered per event.
    pub(crate) fn zone_has_sub(&self, event: Event) -> bool {
        if self.dead.load(Ordering::Relaxed) {
            return false;
        }
        let key = event.id();
        self.sync_subs();
        if let Some(&b) = self
            .zone_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            return b;
        }
        let b = self.ask(|tx| Req::ZoneHasSub(event, tx)).unwrap_or(false);
        self.zone_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, b);
        b
    }

    /// `PlayerHasQuestSub` (the player scripts are loaded on first use), asked each time.
    pub(crate) fn player_has_sub(&self, event: Event) -> bool {
        if self.dead.load(Ordering::Relaxed) {
            return false;
        }
        let (has, missing) = self
            .ask(|tx| Req::PlayerHasSub(event, tx))
            .unwrap_or_default();
        *self
            .player_missing
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = missing;
        has
    }

    /// `BotHasQuestSub`
    pub(crate) fn bot_has_sub(&self, event: Event) -> bool {
        if self.dead.load(Ordering::Relaxed) {
            return false;
        }
        self.ask(|tx| Req::BotHasSub(event, tx)).unwrap_or(false)
    }

    /// `ItemHasQuestSub` (loads the item's script on first use).
    pub(crate) fn item_has_sub(&self, item_id: u32, script: &str, event: Event) -> bool {
        if self.dead.load(Ordering::Relaxed) {
            return false;
        }
        self.ask(|tx| Req::ItemHasSub(item_id, script.to_string(), event, tx))
            .unwrap_or(false)
    }

    /// `EventItem`: the reply and the item's scale factor after the handlers.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn event_item(
        &self,
        srv: Option<&mut Server>,
        snap: Snapshot,
        client: EntRef,
        item: ItemInfo,
        script: String,
        event: Event,
        data: String,
        extra_data: u32,
        exp: u32,
        mob: Option<EntRef>,
        extra_items: Vec<ItemInfo>,
    ) -> (Reply, u32) {
        let exp_out = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(exp));
        let o = exp_out.clone();
        let r = self.call_on(srv, |reply| Req::Item {
            event,
            client,
            item,
            script,
            data,
            extra_data,
            exp,
            mob,
            extra_items,
            exp_out: o,
            snap,
            reply,
        });
        (r, exp_out.load(Ordering::Relaxed))
    }

    /// `SpellHasQuestSub` (loads the spell's script on first use).
    fn spell_has_sub(&self, spell_id: u32, event: Event) -> bool {
        if self.dead.load(Ordering::Relaxed) {
            return false;
        }
        self.ask(|tx| Req::SpellHasSub(spell_id, event, tx))
            .unwrap_or(false)
    }
}

/// The `qs_player_aa_rate_hourly` upsert of `Client::SetEXP` (`QueryServ:PlayerLogAARate`).
fn aa_rate_query(character_id: u32, points: u32) -> String {
    format!(
        "INSERT INTO `qs_player_aa_rate_hourly` (char_id, aa_count, hour_time) VALUES ({character_id}, {points}, UNIX_TIMESTAMP() - MOD(UNIX_TIMESTAMP(), 3600)) ON DUPLICATE KEY UPDATE `aa_count` = `aa_count` + {points}"
    )
}

/// The amount and percent parts of a `Client::SetEXP` gain message (`Character:ShowExpValues`
/// 1 and 2); empty below those levels.
pub(crate) fn exp_amount_texts(
    show: i32,
    exp: u64,
    aa: u64,
    exp_percent: f32,
    aa_percent: f32,
) -> (String, String) {
    let amount = if show >= 1 {
        if exp > 0 && aa > 0 {
            format!("({exp}) ({aa})")
        } else if exp > 0 {
            format!("({exp})")
        } else {
            format!("({aa}) AA")
        }
    } else {
        String::new()
    };
    let percent = if show >= 2 {
        if exp > 0 && aa > 0 {
            format!("({exp_percent:.3}%, {aa_percent:.3}%AA)")
        } else if exp > 0 {
            format!("({exp_percent:.3}%)")
        } else {
            format!("({aa_percent:.3}%AA)")
        }
    } else {
        String::new()
    };
    (amount, percent)
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
thread_local! {
    /// The events `quest_event_spell` was called with on this thread (tests run on their own thread).
    pub(crate) static RAISED_SPELL_EVENTS: std::cell::RefCell<Vec<Event>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    /// How often a script made the zone send all of its entities (`snap_all`), on this test's thread.
    pub(crate) static WHOLE_ZONE_SNAPSHOTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}
