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

/// The Lua mods' hooks for the formulas (`eq_formulas::mods::ModHooks`): the formulas run without the
/// server at hand, so the event's mobs are what the formula `Mob` holds (shortcut: level, class, race, gender,
/// hit points, mana; a script's reads beyond that find nothing) and the script's actions wait for the next
/// `quest_flush`. Skipped while an event of the script thread is running (it is waiting on the zone).
pub(crate) struct ModBridge {
    tx: Mutex<Sender<Req>>,
    hooks: Arc<Mutex<std::collections::HashSet<String>>>,
    busy: Arc<AtomicBool>,
    pending: Mutex<Vec<Action>>,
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
        if self.busy.load(Ordering::Relaxed) || !self.hooks.lock().ok()?.contains(hook) {
            return None;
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
        Some(eq_formulas::mods::ModCall {
            ignore_default: o.ignore_default,
            ret: o.num(),
            flag: o.flag(),
        })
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

impl ThreadHost {
    /// What a script asks for. The C++ acts inside the call, so a script that reads right after a write sees it
    /// and what the player receives comes in the script's order: an action the zone can do synchronously
    /// (`Action::runs_now`) is done now, on the zone thread (`ask`), and the entities it touched are read again.
    /// Once something is queued (an action that needs the database) everything after it queues too, so the
    /// order of the script holds; with no server to ask (the engine run alone) everything queues.
    fn push(&self, a: Action) {
        if self.actions.borrow().is_empty() && a.runs_now() {
            let touched = a.touched();
            let now = a.clone();
            if let Some(Some(fresh)) = self.ask(move |s| s.quest_apply_now(now, &touched)) {
                let mut cur = self.cur.borrow_mut();
                for (id, e) in fresh {
                    cur.insert(id, Rc::new(e));
                }
                return;
            }
        }
        // NPC::ModifyNPCStat acts inside the call in the C++: here the change keeps its place in the queue, and what the
        // script reads from now on has it
        let changed = match &a {
            Action::Do(HostAction::ModifyNpcStat { id, stat, value }) => {
                let change = (*id as u16, stat.clone(), value.clone());
                self.overlay.borrow_mut().stats.push(change);
                Some(*id)
            }
            _ => None,
        };
        let changes_tasks = a.task_client().map(|id| (id, a.clone()));
        if let Action::Do(HostAction::Spawn {
            id: Some(id), pos, ..
        }) = &a
        {
            self.place_pending(*id, *pos);
        }
        self.actions.borrow_mut().push(a);
        if let Some(id) = changed {
            self.reread(id);
        }
        if let Some((id, a)) = changes_tasks {
            self.predict_tasks(id, a);
        }
    }

    /// Where a promised NPC will stand: the lists of this event and of the ones after it show it there.
    fn place_pending(&self, id: u32, pos: [f32; 4]) {
        let Some(mut info) = self.cur.borrow().get(&id).map(|e| (**e).clone()) else {
            return;
        };
        (info.pos, info.spawn_point) = (pos, pos);
        self.cur.borrow_mut().insert(id, Rc::new(info.clone()));
        self.ask(move |s| {
            if let Ok(mut k) = s.entity.reserved_info.lock() {
                k.insert(id as u16, info);
            }
        });
    }

    /// Reads an entity again that the event's snapshot already holds.
    fn reread(&self, id: u32) {
        if !self.cur.borrow().contains_key(&id) {
            return;
        }
        let fresh = self.ask(move |s| {
            let mut snap = Snapshot::new();
            s.snap_add(&mut snap, id);
            snap
        });
        let mut cur = self.cur.borrow_mut();
        for (id, e) in fresh.into_iter().flatten() {
            cur.insert(id, Rc::new(e));
        }
    }

    /// The script reads the task state as its queued change `a` will leave it
    /// (`Server::quest_task_predict`).
    fn predict_tasks(&self, id: u32, a: Action) {
        let view = self.task_views.borrow_mut().remove(&id);
        let Some(Some((view, fresh))) = self.ask(move |s| {
            let client = id as u16;
            let mut view =
                view.or_else(|| Some(Box::new(s.entity.clients.get(&client)?.tasks.clone())))?;
            let mut fresh = Snapshot::new();
            s.with_task_view(client, &mut view, |s| {
                s.quest_task_predict(&a);
                s.snap_add(&mut fresh, id);
            });
            Some((view, fresh.remove(&id)))
        }) else {
            return;
        };
        self.task_views.borrow_mut().insert(id, view);
        if let (Some(fresh), Some(e)) = (fresh, self.cur.borrow_mut().get_mut(&id)) {
            let e = Rc::make_mut(e);
            e.tasks_active = fresh.tasks_active;
            e.task_activities_active = fresh.task_activities_active;
            e.tasks_completed = fresh.tasks_completed;
        }
    }

    fn get<T>(&self, id: u32, f: impl FnOnce(&EntInfo) -> T, default: T) -> T {
        self.ent(id).map_or(default, |e| f(&e))
    }

    /// One entity as the running event sees it. An entity the event was not sent with makes the
    /// zone thread hand over the rest of the zone once (`fill`); the zone does not change while
    /// it waits for the event, so that is the snapshot the event would have been sent with.
    fn ent(&self, id: u32) -> Option<Rc<EntInfo>> {
        if let Some(e) = self.cur.borrow().get(&id) {
            return Some(e.clone());
        }
        if self.fill() {
            self.cur.borrow().get(&id).cloned()
        } else {
            None
        }
    }

    /// Every entity of the zone into `cur`, once per event; true when that fetched something.
    /// An entity the event came with stays as sent (an NPC that already left the zone's lists).
    fn fill(&self) -> bool {
        if self.complete.replace(true) {
            return false;
        }
        let Some(all) = self.ask(|s| s.snap_all()) else {
            return false;
        };
        let mut cur = self.cur.borrow_mut();
        for (id, e) in all {
            cur.entry(id).or_insert_with(|| Rc::new(e));
        }
        true
    }

    /// The event's entities replace the last event's; `complete` when nothing is to be fetched.
    fn begin(&self, snap: Snapshot, complete: bool) {
        let mut cur = self.cur.borrow_mut();
        cur.clear();
        cur.extend(snap.into_iter().map(|(id, e)| (id, Rc::new(e))));
        self.complete.set(complete);
    }

    fn end(&self) {
        *self.overlay.borrow_mut() = VarOverlay::default();
        self.task_views.borrow_mut().clear();
        self.cur.borrow_mut().clear();
        self.complete.set(true);
    }

    /// `SharedDatabase::GetItem` from the script thread: the zone's item, else its row read now
    /// (the zone reads items as they are needed, the C++ has them all; a quest's item link of an
    /// item nobody in the zone had came out empty)
    fn item(&self, item_id: u32) -> Option<Arc<crate::item_data::ItemData>> {
        if let Some(i) = self.ask(move |s| s.get_item(item_id)).flatten() {
            return Some(i);
        }
        self.instances.item(item_id).map(Arc::new)
    }

    /// Reads the live zone from the script thread: the zone thread runs `f` while it waits for the
    /// event (None outside an event, or when the caller has no server to ask, as in unit tests).
    fn ask<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Server) -> T + Send + 'static,
    ) -> Option<T> {
        let back = self.back.borrow().clone()?;
        let stats = self.overlay.borrow().stats.clone();
        let (tx, rx) = channel();
        back.send(Back::Ask(Box::new(move |s| {
            let _ = tx.send(s.with_stats(&stats, f));
        })))
        .ok()?;
        rx.recv().ok()
    }
}

impl ThreadHost {
    /// An NPC type (of the zone's table, else the database). `Some(None)`: there is no such type; `None`: it cannot be
    /// asked.
    fn npc_type_row(&self, npc_type: u32) -> Option<Option<Arc<NpcType>>> {
        let (loaded, disable_last) = self.ask(move |s| {
            let z = s.zone.as_ref();
            (
                z.and_then(|z| z.spawns.npctable.get(&npc_type).cloned()),
                s.rules.b("NPC:DisableLastNames"),
            )
        })?;
        if loaded.is_some() {
            return Some(loaded);
        }
        self.instances.write(async |db| {
            let mut own = Default::default();
            db.load_npc_types_data(&mut own, npc_type, None, disable_last)
                .await
        })
    }
}

impl ThreadHost {
    /// Upstream applies an expedition change before the call returns (DynamicZoneBase::AddLockout writes the
    /// rows and its own object), so a script writes the rows now and reads them back; only the zone's half is
    /// queued (`Some(Some)`; `Some(None)`: there is none). `None`: queue the action as it is.
    fn dz_write_now(&self, action: &HostAction) -> Option<Option<Action>> {
        use eq_quest_lua::{DzOpKind, MobOp};
        match action {
            HostAction::DzOp {
                dz_id,
                op: DzOpKind::SetLootEvent { id, kind, event },
            } => {
                // zone memory, set again when the queued action runs (a dz this script created)
                let (dz, id, kind, event) = (*dz_id, *id, *kind, event.clone());
                self.ask(move |s| s.dz_set_loot_event(dz, id, kind, event));
                None
            }
            // only world shortens an instance: nothing to write here
            HostAction::DzOp {
                op: DzOpKind::SetDuration(_),
                ..
            } => None,
            HostAction::DzOp { dz_id, op } => {
                let (id, o) = (*dz_id, op.clone());
                let (mult, zone_id, mine) = self.ask(move |s| {
                    let mult = s.rules.r("Expedition:LockoutDurationMultiplier");
                    (mult, s.dz_op_zone(&o), s.dzs.get(&id).cloned())
                })?;
                let op = op.clone();
                let done = self.instances.write(async move |db| {
                    // C++ computes from its own lockouts, which may be ahead of the rows. A failed load: all of
                    // the zone's copy, so that a later change in this event cannot overtake this one.
                    let dz = match (db.dz_load_any(id).await, mine) {
                        (Some(dz), Some(mine)) => crate::dz_db::Dz {
                            lockouts: mine.lockouts,
                            ..dz
                        },
                        (dz, mine) => dz.or(mine)?,
                    };
                    let written = crate::dz::dz_write(&db, &dz, mult, zone_id, &op).await;
                    Some(written.map(|l| Action::DzWritten(Box::new((dz, op, l)))))
                });
                let done = done.flatten();
                if let Some(Some(Action::DzWritten(w))) = &done {
                    let (op, l) = (w.1.clone(), w.2.clone());
                    self.ask(move |s| s.dz_keep_change(id, &op, l.as_ref()));
                }
                done
            }
            HostAction::DzLockoutOp {
                character,
                kind,
                expedition,
                event,
                seconds,
                uuid,
            } => {
                let (character, kind) = (*character, *kind);
                let (targets, mult) = self.ask(move |s| {
                    let mult = s.rules.r("Expedition:LockoutDurationMultiplier");
                    (s.dz_lockout_targets(character, kind), mult)
                })?;
                if targets.is_empty() {
                    return Some(None);
                }
                let seconds = *seconds;
                let (expedition, event, uuid) = (expedition.clone(), event.clone(), uuid.clone());
                self.instances.write(async move |db| {
                    crate::quest_dz_lockouts::write(
                        &db,
                        &targets,
                        kind,
                        &expedition,
                        &event,
                        seconds,
                        &uuid,
                        mult,
                    )
                    .await
                    .then_some(Action::DzLockoutRows(targets))
                })
            }
            // Client::AddDzLockout(.., update_db): the character row, then the timers
            HostAction::MobOp {
                id,
                op:
                    MobOp::AddDzLockout {
                        expedition,
                        event,
                        seconds,
                        uuid,
                    },
            } => {
                let id = u16::try_from(*id).ok()?;
                let client = self.ask(move |s| {
                    let mult = s.rules.r("Expedition:LockoutDurationMultiplier");
                    s.entity.clients.get(&id).map(|c| (c.character_id, mult))
                })?;
                let Some((cid, mult)) = client else {
                    return Some(None);
                };
                let l = crate::dz_db::DzLockout::create(
                    expedition,
                    event,
                    *seconds,
                    uuid,
                    mult,
                    crate::unix_now(),
                );
                self.instances.write(async move |db| {
                    db.dz_add_character_lockout(&[cid], &l).await;
                    Some(Action::DzLockoutRows(vec![cid]))
                })
            }
            _ => None,
        }
    }
}

impl QuestHost for ThreadHost {
    fn handlers_changed(&self) {
        self.changes.fetch_add(1, Ordering::Release);
    }

    fn zone_short_name(&self) -> String {
        self.zone.clone()
    }
    fn instance_version(&self) -> u32 {
        self.version
    }
    fn zone_loaded(&self) -> bool {
        !self.booting.get()
    }
    fn reserve_entity_id(&self) -> u32 {
        match self
            .ask(|s| s.entity.reserve_spawn(u32::MAX, false))
            .flatten()
        {
            Some(eq_quest_lua::SpawnSlot::Reserved(id)) => id,
            _ => 0,
        }
    }
    fn spawn_slot(&self, npc_type: u32, unique: bool) -> Option<eq_quest_lua::SpawnSlot> {
        // QuestManager::spawn2 / unique_spawn: a type that LoadNPCTypesData does not give (no row, or the read
        // failed) is nil and nothing is spawned, so the spawn must not be queued to try again later
        let row = match self.npc_type_row(npc_type) {
            Some(None) => {
                log!(Quests, "eq.spawn2: NPC type {npc_type} was not found");
                return Some(eq_quest_lua::SpawnSlot::Refused);
            }
            r => r.flatten(),
        };
        let slot = self
            .ask(move |s| s.entity.reserve_spawn(npc_type, unique))
            .flatten();
        // EntityList::AddNPC is inside the call: the lists this event has read get it too
        if let Some(eq_quest_lua::SpawnSlot::Reserved(id)) = slot {
            let made =
                row.and_then(|t| self.ask(move |s| s.npc_info(&Npc::new(t, 0, [0.0; 4], None))));
            let info = made.unwrap_or_else(|| crate::quest_api::pending_npc_info(npc_type));
            self.cur.borrow_mut().insert(id, Rc::new(info));
        }
        slot
    }
    fn client_item_at(
        &self,
        client: u32,
        slot: i16,
        bag: Option<u8>,
    ) -> Option<eq_quest_lua::SlotItem> {
        self.ask(move |s| {
            let c = s.entity.clients.get(&(client as u16))?;
            // Inventory::GetItem(slot, bagidx) = GetItem(CalcSlotId(slot, bagidx))
            let slot = match bag {
                Some(b) => crate::inventory_profile::InventoryProfile::calc_slot_id2(slot, b),
                None => slot,
            };
            let inst = c.items.inv.get(slot)?;
            let info = |i: &crate::item_instance::ItemInstance| crate::item_scripts::item_info(i);
            // ItemInstance::GetAugment: only a common item has augments
            let augments = if inst.is_class_common() {
                (0..6u8).map(|i| inst.get(i).map(info)).collect()
            } else {
                Vec::new()
            };
            Some(eq_quest_lua::SlotItem {
                item: info(inst),
                augments,
            })
        })
        .flatten()
    }
    fn bot_item_at(&self, bot: u32, slot: i16) -> Option<eq_quest_lua::SlotItem> {
        self.ask(move |s| {
            let inst = s.bot_worn_instance(bot as u16, slot)?;
            let info = |i: &crate::item_instance::ItemInstance| crate::item_scripts::item_info(i);
            let augments = if inst.is_class_common() {
                (0..6u8).map(|i| inst.get(i).map(info)).collect()
            } else {
                Vec::new()
            };
            Some(eq_quest_lua::SlotItem {
                item: info(&inst),
                augments,
            })
        })
        .flatten()
    }
    fn class_name_level(&self, class: u8, level: u8) -> String {
        crate::names::class_name_level(class, level).to_string()
    }
    fn spell_field(
        &self,
        spell_id: u32,
        name: &str,
        index: usize,
    ) -> Option<eq_quest_lua::ItemVal> {
        let name = name.to_string();
        self.ask(move |s| {
            let id = u16::try_from(spell_id).ok()?;
            let d = s.spells.get(id)?;
            crate::quest_spell_fields::spell_field(d, &name, index).or_else(|| {
                // the spdat.cpp predicates and getters of the `eq` table
                let get = |i: u16| s.spells.get(i).cloned();
                let ctx = crate::quest_spell_preds::Ctx {
                    get: &get,
                    zone_type: s.zone.as_ref().map_or(0, |z| i32::from(z.zone_type)),
                    resurrection_ids: [
                        s.rules.i("Character:ResurrectionSicknessSpellID"),
                        s.rules.i("Character:OldResurrectionSicknessSpellID"),
                    ],
                    max_level: s.rules.i("Character:MaxLevel"),
                };
                crate::quest_spell_preds::spell_pred(d, &ctx, &name, index)
            })
        })
        .flatten()
    }
    fn is_invisible_to(&self, me: u32, other: u32) -> bool {
        let (Ok(me), Ok(other)) = (u16::try_from(me), u16::try_from(other)) else {
            return false;
        };
        self.ask(move |s| s.is_invisible_to(me, other))
            .unwrap_or(false)
    }
    fn zone_spell_blocked(&self, spell_id: u32, at: [f32; 3]) -> bool {
        self.ask(move |s| {
            s.zone.as_ref().is_some_and(|z| {
                crate::blocked_spells::is_spell_blocked(&z.blocked_spells, spell_id, at)
            })
        })
        .unwrap_or(false)
    }
    fn zone_field(&self, name: &str) -> Option<eq_quest_lua::ItemVal> {
        let name = name.to_string();
        self.ask(move |s| {
            // WorldContentService::IsContentFlagEnabled
            if let Some(flag) = name.strip_prefix("ContentFlag:") {
                return Some(eq_quest_lua::ItemVal::Bool(
                    s.content.is_content_flag_enabled(flag),
                ));
            }
            let z = s.zone.as_ref()?;
            let row =
                s.store
                    .zone_with_fallback(&s.rules, z.zone_id, i32::from(z.instance_version));
            crate::quest_zone_fields::zone_field(z, row, &name)
        })
        .flatten()
    }
    fn item_field(&self, item_id: u32, name: &str) -> Option<eq_quest_lua::ItemVal> {
        let d = self.item(item_id)?;
        crate::quest_item_fields::item_field(&d, name)
    }
    fn item_link(&self, item_id: u32) -> String {
        self.item(item_id)
            .map(|i| crate::inventory::item_link(Some(&i)))
            .unwrap_or_default()
    }
    fn find_ground_z(&self, id: u32, x: f32, y: f32, z_offset: f32) -> f32 {
        self.ask(move |s| s.quest_find_ground_z(id as u16, x, y, z_offset))
            .unwrap_or(eq_map::BEST_Z_INVALID)
    }
    fn client_ldon_stats(&self, client: u32) -> Option<eq_quest_lua::LdonStats> {
        self.ask(move |s| {
            s.entity.clients.get(&(client as u16)).map(|c| {
                let p = &c.pp;
                eq_quest_lua::LdonStats {
                    wins: [
                        p.ldon_wins_guk,
                        p.ldon_wins_mir,
                        p.ldon_wins_mmc,
                        p.ldon_wins_ruj,
                        p.ldon_wins_tak,
                    ],
                    losses: [
                        p.ldon_losses_guk,
                        p.ldon_losses_mir,
                        p.ldon_losses_mmc,
                        p.ldon_losses_ruj,
                        p.ldon_losses_tak,
                    ],
                    points: [
                        p.ldon_points_guk,
                        p.ldon_points_mir,
                        p.ldon_points_mmc,
                        p.ldon_points_ruj,
                        p.ldon_points_tak,
                    ],
                }
            })
        })
        .flatten()
    }
    fn mob_get(&self, id: u32, key: &'static str, args: [f64; 2]) -> Option<f64> {
        if matches!(key, "LearnListCount" | "LearnListAt") && self.instances.learn_gates_active() {
            // the lists of `Client:GetLearnableDisciplines` / `GetScribeableSpells`, through the globals and
            // buckets gates (the answers of one script call share a cache for a moment)
            let packed = args[0] as u32;
            let fresh = |c: &Option<LearnCache>| {
                c.as_ref().is_some_and(|c| {
                    c.id == id
                        && c.packed == packed
                        && c.at.elapsed() < std::time::Duration::from_secs(2)
                })
            };
            if !fresh(&self.learn_cache.borrow()) {
                let (ids, cid) = self
                    .ask(move |s| s.quest_learn_ids(id as u16, packed))
                    .flatten()?;
                let ids = self.instances.filter_learnable(ids, cid);
                *self.learn_cache.borrow_mut() = Some(LearnCache {
                    id,
                    packed,
                    at: Instant::now(),
                    ids,
                });
            }
            let cache = self.learn_cache.borrow();
            let list = &cache.as_ref()?.ids;
            return Some(match key {
                "LearnListCount" => list.len() as f64,
                _ => f64::from(*list.get(args[1] as usize)?),
            });
        }
        if key == "IsDiscTome" {
            // the item by the script thread's loader (an item the zone has not read yet is still an item); the
            // spell checks by the zone
            let item = self.item(args[0] as i64 as u32)?;
            return self
                .ask(move |s| f64::from(u8::from(s.is_disc_tome_item(&item))))
                .or(Some(0.0));
        }
        if key == "GetInstrumentMod" {
            // Mob::GetInstrumentMod may roll the focus effects: it needs the zone mutably
            return self
                .ask(move |s| s.quest_instrument_mod(id as u16, args[0] as i64 as u16))
                .flatten();
        }
        let view = self.task_views.borrow_mut().remove(&id);
        let Some(mut view) = view else {
            return self
                .ask(move |s| s.quest_mob_get(id as u16, key, args))
                .flatten();
        };
        let (view, r) = self.ask(move |s| {
            let client = id as u16;
            let r = s.with_task_view(client, &mut view, |s| s.quest_mob_get(client, key, args));
            (view, r)
        })?;
        self.task_views.borrow_mut().insert(id, view);
        r
    }
    fn mob_get_list(&self, id: u32, key: &'static str) -> Option<Vec<u32>> {
        self.ask(move |s| s.quest_mob_get_list(id as u16, key))
            .flatten()
    }
    fn mob_get_str(&self, id: u32, key: &'static str, args: [f64; 2]) -> Option<String> {
        self.ask(move |s| s.quest_mob_get_str(id as u16, key, args))
            .flatten()
    }
    fn gm_command_check(&self, client: u32, message: &str, ignore_status: bool) -> Option<i32> {
        let message = message.as_bytes().to_vec();
        self.ask(move |s| {
            s.gm_commands.loaded.then(|| {
                s.command_access(client as u16, &message, ignore_status)
                    .map_or_else(|e| e.0, |_| 0)
            })
        })
        .flatten()
    }
    fn mob_query(&self, id: u32, q: eq_quest_lua::MobQuery) -> i64 {
        self.ask(move |s| {
            s.quest_mob_query_mut(id as u16, q)
                .unwrap_or_else(|| s.quest_mob_query(id as u16, q))
        })
        .unwrap_or(0)
    }
    fn check_los(&self, id: u32, to: eq_quest_lua::LosTarget) -> bool {
        // no map: everything is in sight for a script (LOS_DEFAULT_CAN_SEE, Mob::CheckLosFN)
        self.ask(move |s| {
            s.zone.as_ref().is_none_or(|z| z.spawns.map.is_none())
                || s.quest_check_los(id as u16, to)
        })
        .unwrap_or(false)
    }
    fn client_count_item(&self, client: u32, item_id: u32) -> u32 {
        self.ask(move |s| s.count_item(client as u16, item_id))
            .unwrap_or(0)
    }
    fn default_race_size(&self, race: i32, gender: i32) -> f32 {
        crate::npc::race_gender_default_height(race, gender)
    }
    fn client_can_have_skill(&self, client: u32, skill: u32) -> bool {
        // SkillCaps::GetSkillCap(class, skill, Character:MaxLevel) > 0 for any class of the character (the berserker piercing
        // swap is for clients older than RoF2 only)
        self.ask(move |s| {
            s.entity.clients.get(&(client as u16)).is_some_and(|c| {
                let level = s.rules.i("Character:MaxLevel").clamp(0, 255) as u8;
                s.combat_data
                    .client_cap(c.class_, c.class_mask, level, skill as usize)
                    > 0
            })
        })
        .unwrap_or(false)
    }
    fn client_mod_faction_level(&self, client: u32, faction: i32) -> i32 {
        self.ask(move |s| s.lua_mod_faction_level(client as u16, faction))
            .unwrap_or(0)
    }
    fn stat_bonuses(&self, id: u32, kind: u8) -> Option<Rc<eq_formulas::StatBonuses>> {
        // the bonuses the formulas see (`client_mob` / `npc_mob`: item, AA and buff bonuses)
        self.ask(move |s| {
            let id = u16::try_from(id).ok()?;
            let m = if let Some(c) = s.entity.clients.get(&id) {
                crate::combat::client_mob(c, &s.combat_data, &s.rules)
            } else {
                crate::combat::npc_mob(s.entity.npcs.get(&id)?, &s.combat_data, &s.rules)
            };
            Some(match kind {
                0 => m.itembonuses,
                1 => m.spellbonuses,
                _ => m.aabonuses,
            })
        })
        .flatten()
        .map(Rc::new)
    }
    fn client_stat(&self, client: u32, stat: usize) -> i32 {
        self.ask(move |s| s.lua_client_stat(client as u16, stat))
            .unwrap_or(0)
    }
    fn client_spells(&self, client: u32) -> eq_quest_lua::ClientSpells {
        self.ask(move |s| {
            s.entity.clients.get(&(client as u16)).map(|c| {
                let (book, mem, disc) = (c.pp.spell_book, c.pp.mem_spells, c.pp.disciplines.values);
                eq_quest_lua::ClientSpells {
                    book: book.to_vec(),
                    mem: mem.to_vec(),
                    disciplines: disc.to_vec(),
                }
            })
        })
        .flatten()
        .unwrap_or_default()
    }
    fn spell_name(&self, spell_id: u32) -> Option<String> {
        let id = u16::try_from(spell_id).ok()?;
        self.ask(move |s| s.spells.get(id).map(|e| e.name.clone()))
            .flatten()
    }
    fn spell_is_beneficial(&self, spell_id: u32) -> bool {
        let Ok(id) = u16::try_from(spell_id) else {
            return false;
        };
        self.ask(move |s| s.spells.get(id).is_some_and(|e| e.is_beneficial()))
            .unwrap_or(false)
    }
    fn client_max_skill(&self, client: u32, skill: u32) -> u32 {
        self.ask(move |s| s.skill_caps_of(client as u16, skill as usize).1)
            .unwrap_or(0)
    }
    fn client_faction_level(&self, client: u32, args: eq_quest_lua::FactionArgs) -> i32 {
        self.ask(move |s| s.lua_faction_level(client as u16, args))
            .unwrap_or(5)
    }
    fn npc_type_name(&self, npc_type_id: u32) -> Option<String> {
        let known = self
            .cur
            .borrow()
            .values()
            .find(|e| e.kind == Some(EntKind::Npc) && e.npc_type_id == npc_type_id)
            .map(|e| e.type_name.clone());
        if known.is_some() || self.complete.get() {
            return known;
        }
        // not among the event's entities: the zone thread looks (no need for the whole zone)
        self.ask(move |s| {
            s.entity
                .npcs
                .values()
                .find(|n| n.npc_type.npc_id == npc_type_id)
                .map(|n| n.npc_type.name.clone())
        })
        .flatten()
    }
    fn npc_type_id(&self, entity_id: u32) -> u32 {
        self.get(
            entity_id,
            |e| {
                // Mob::GetNPCTypeID: an NPC's corpse keeps it (zone/corpse.cpp)
                if matches!(e.kind, Some(EntKind::Npc | EntKind::Corpse)) {
                    e.npc_type_id
                } else {
                    0
                }
            },
            0,
        )
    }
    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    fn is_valid_spell(&self, spell_id: u32) -> bool {
        // Spells::is_valid
        spell_id >= 2
            && self
                .valid_spells
                .borrow()
                .get(spell_id as usize)
                .copied()
                .unwrap_or(false)
    }
    fn mob_name(&self, id: u32) -> String {
        self.get(id, |e| e.name.clone(), String::new())
    }
    fn mob_hp(&self, id: u32) -> i64 {
        self.get(id, |e| e.hp, 0)
    }
    fn mob_level(&self, id: u32) -> i32 {
        self.get(id, |e| e.level, 0)
    }
    fn mob_say(&self, id: u32, msg: &str, _language: Option<u8>) {
        self.push(Action::Say(id, msg.into()));
    }
    fn mob_shout(&self, id: u32, msg: &str, _language: Option<u8>) {
        self.push(Action::Shout(id, msg.into()));
    }
    fn mob_emote(&self, id: u32, msg: &str) {
        self.push(Action::Emote(id, msg.into()));
    }
    fn mob_message(&self, id: u32, msg_type: u32, msg: &str) {
        self.push(Action::Message(id, msg_type, msg.into()));
    }
    fn client_add_exp(&self, id: u32, exp: u32) {
        self.actions.borrow_mut().push(Action::AddExp(id, exp));
    }
    fn client_summon_item(&self, id: u32, item: &SummonItem) {
        self.actions
            .borrow_mut()
            .push(Action::Summon(id, item.clone()));
    }
    fn mob_info(&self, id: u32) -> Option<MobInfo> {
        self.ent(id).map(|e| (*e).clone())
    }
    fn mob(&self, id: u32) -> Option<Rc<MobInfo>> {
        self.ent(id)
    }
    fn entities(&self, kind: EntKind) -> Vec<EntRef> {
        self.fill();
        let mut v: Vec<EntRef> = self
            .cur
            .borrow()
            .iter()
            .filter(|(_, e)| e.kind == Some(kind))
            .map(|(&id, _)| EntRef { id, kind })
            .collect();
        v.sort_by_key(|r| r.id);
        v
    }
    fn act(&self, action: HostAction) {
        match self.dz_write_now(&action) {
            Some(Some(a)) => self.push(a),
            Some(None) => {}
            None => self.push(Action::Do(action)),
        }
    }
    fn rule(&self, name: &str) -> Option<String> {
        self.rules.borrow().get(name).cloned()
    }
    fn rule_at(&self, kind: char, index: i64) -> Option<String> {
        use crate::rules::Kind;
        let k = match kind {
            'I' => Kind::Int,
            'R' => Kind::Real,
            'B' => Kind::Bool,
            _ => Kind::Str,
        };
        let (name, _, _) = crate::rule_defaults::DEFAULTS
            .iter()
            .filter(|r| r.1 == k)
            .nth(usize::try_from(index).ok()?)?;
        self.rule(name)
    }
    fn zone_ids(&self) -> (u32, u32, String) {
        self.zone_ids.clone()
    }
    fn client_has_item(&self, id: u32, item_id: u32) -> bool {
        self.get(id, |e| e.items.contains(&item_id), false)
    }
    fn task_selector(&self, client_id: u32, mob_id: u32, tasks: &[u32], ignore_cooldown: bool) {
        self.actions.borrow_mut().push(Action::TaskSelector {
            client_id,
            mob_id,
            tasks: tasks.to_vec(),
            ignore_cooldown,
        });
    }
    fn assign_task(
        &self,
        client_id: u32,
        mob_id: u32,
        task_id: u32,
        enforce_level_requirement: bool,
    ) {
        self.push(Action::AssignTask {
            client_id,
            mob_id,
            task_id,
            enforce_level_requirement,
        });
    }
    /// `QuestInterface::AddError` (quest_interface.h:370-373): in both categories. Quests is off by default, QuestErrors goes to
    /// the console and to the GMs' chat.
    fn log_quest_error(&self, msg: &str) {
        log!(Quests, "{msg}");
        log!(QuestErrors, "{}", msg.trim());
    }
    fn log_line(&self, category: &str, msg: &str) {
        match category {
            "combat" => log!(Combat, "{}", msg.trim()),
            "spells" => log!(Spells, "{}", msg.trim()),
            "error" => log!(Error, "{}", msg.trim()),
            _ => log!(Quests, "{}", msg.trim()),
        }
    }
    fn log_debug(&self, level: i32, msg: &str) {
        match level {
            1 => eq_log::log!(General, QuestDebug, "{msg}"),
            2 => eq_log::log!(Detail, QuestDebug, "{msg}"),
            _ => {}
        }
    }
    fn timing_on(&self) -> bool {
        self.metrics.is_some()
    }
    fn quest_timing(&self, script: &str, event: &str, elapsed: Duration, failed: bool) {
        if let Some(m) = &self.metrics {
            m.lua_event(script, event, elapsed, failed);
        }
    }
    fn race_name(&self, race: u16) -> String {
        crate::names::race_name(race).to_string()
    }
    fn class_name(&self, class: u8) -> String {
        crate::names::class_name(class).to_string()
    }
    fn client_take_money(&self, client: u32, copper: u64, update_client: bool) -> bool {
        // what this event already took is still queued, so it is counted against the purse
        let taken: u64 = self
            .actions
            .borrow()
            .iter()
            .filter_map(|a| match a {
                Action::Do(HostAction::TakeMoneyFromPP {
                    client: c, copper, ..
                }) if *c == client => Some(*copper),
                _ => None,
            })
            .fold(0, u64::saturating_add);
        // C++ applies a script's adds at once: the coin this event queued is in the purse for a later take
        let added: u64 = self
            .actions
            .borrow()
            .iter()
            .filter_map(|a| match a {
                Action::Do(HostAction::AddMoneyToPP {
                    client: c,
                    copper,
                    silver,
                    gold,
                    platinum,
                    ..
                })
                | Action::Do(HostAction::GiveCash {
                    client: c,
                    copper,
                    silver,
                    gold,
                    platinum,
                }) if *c == client => Some(
                    u64::from(*copper)
                        + u64::from(*silver) * 10
                        + u64::from(*gold) * 100
                        + u64::from(*platinum) * 1000,
                ),
                // Client:AddPlatinum(platinum)
                Action::Do(HostAction::MobOp {
                    id,
                    op: eq_quest_lua::MobOp::Set { key, args },
                }) if *key == "AddPlatinum" && *id == client => {
                    Some((args[0].max(0.0) as u64).saturating_mul(1000))
                }
                _ => None,
            })
            .fold(0, u64::saturating_add);
        let Some(have) = self
            .ask(move |s| {
                s.entity
                    .clients
                    .get(&(client as u16))
                    .map(|c| c.get_carried_money())
            })
            .flatten()
        else {
            return false;
        };
        let have = have.saturating_add(added);
        if (have as i64).saturating_sub(taken as i64) < copper as i64 {
            return false;
        }
        self.act(HostAction::TakeMoneyFromPP {
            client,
            copper,
            update_client,
        });
        true
    }
    fn heading_angle(&self, from: [f32; 2], to: [f32; 2]) -> f32 {
        eq_map::position::calculate_heading_angle_between_positions(from[0], from[1], to[0], to[1])
    }
    fn eq_time(&self) -> (u8, u8) {
        let v = self.clock.load(Ordering::Relaxed);
        (((v >> 8) as u8).max(1), v as u8)
    }
    fn inventory_calc(&self, kind: u8, a: i32, b: i32) -> i32 {
        use crate::inventory_profile::InventoryProfile as P;
        match kind {
            0 => i32::from(P::calc_slot_id(a as i16)),
            1 => i32::from(P::calc_slot_id2(a as i16, b as u8)),
            2 => i32::from(P::calc_bag_idx(a as i16)),
            3 => i32::from(P::calc_slot_from_material(a as u8)),
            4 => i32::from(P::calc_material_from_slot(a as i16)),
            _ => 0,
        }
    }
    fn corpse_info(&self, id: u32) -> Option<eq_quest_lua::CorpseInfo> {
        self.ask(move |s| s.quest_corpse_info(id)).flatten()
    }
    fn object_ids(&self) -> Vec<u32> {
        self.ask(|s| s.entity.objects.keys().map(|&k| u32::from(k)).collect())
            .unwrap_or_default()
    }
    fn object_info(&self, id: u32) -> Option<eq_quest_lua::ObjectInfo> {
        self.ask(move |s| s.quest_object_info(id)).flatten()
    }
    fn spawn_ids(&self) -> Vec<u32> {
        self.ask(|s| {
            s.zone
                .as_ref()
                .map(|z| z.spawns.spawn2_list.iter().map(|p| p.spawn2_id).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default()
    }
    fn spawn_info(&self, id: u32) -> Option<eq_quest_lua::SpawnInfo> {
        self.ask(move |s| s.quest_spawn_info(id)).flatten()
    }
    fn door_ids(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .doors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .copied()
            .collect();
        v.sort_unstable();
        v
    }
    fn door_info(&self, door_id: u32) -> Option<eq_quest_lua::DoorInfo> {
        self.doors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&door_id)
            .cloned()
    }
    fn data_call(&self, call: eq_quest_lua::DataCall) -> Option<String> {
        // Client::GetAlternateCurrencyValue reads the client, whose balance may not be written yet
        if let eq_quest_lua::DataCall::AltCurrencyValue {
            char_id,
            currency_id,
        } = call
            && let Some(Some(v)) = self.ask(move |s| {
                s.entity
                    .clients
                    .values()
                    .find(|c| c.character_id == char_id && c.alt_currency_loaded)
                    .map(|c| c.alt_currency.get(&currency_id).copied().unwrap_or(0))
            })
        {
            return Some(v.to_string());
        }
        self.instances.data(call)
    }
    fn bot_row(&self, bot_id: u32) -> Option<eq_quest_lua::BotRow> {
        self.instances.bot_row(bot_id)
    }
    fn bot_ids(&self, character_id: u32, class_id: u8) -> Vec<u32> {
        self.instances.bot_ids(character_id, class_id)
    }
    fn sql_open(
        &self,
        conn: eq_quest_lua::SqlConn,
        own: bool,
    ) -> Result<Rc<dyn eq_quest_lua::SqlSession>, String> {
        Ok(self.instances.sql_open(conn, own)?)
    }
    fn sql_end_event(&self) {
        self.instances.sql_end_event();
    }
    // the entity variables and the zone variables are the zone's own stores (`quest_prox`), the ones
    // the cross zone messages and the GM commands use too
    fn entity_var(&self, id: u32, name: &str) -> Option<String> {
        let id = u16::try_from(id).ok()?;
        let key = (id, name.to_string());
        if let Some(w) = self.overlay.borrow().entity.get(&key) {
            return w.clone();
        }
        if self.overlay.borrow().entity_cleared.contains(&key.0) {
            return None;
        }
        self.ask(move |s| s.quest_prox.npc_vars.get(&key).cloned())
            .flatten()
    }
    fn set_entity_var(&self, id: u32, name: &str, value: &str) {
        let Ok(id) = u16::try_from(id) else { return };
        self.overlay
            .borrow_mut()
            .entity
            .insert((id, name.to_string()), Some(value.to_string()));
        self.push(Action::Var(VarWrite::Entity(
            id,
            name.to_string(),
            Some(value.to_string()),
        )));
    }
    fn delete_entity_var(&self, id: u32, name: &str) -> bool {
        let existed = self.entity_var(id, name).is_some();
        if let Ok(id) = u16::try_from(id) {
            self.overlay
                .borrow_mut()
                .entity
                .insert((id, name.to_string()), None);
            self.push(Action::Var(VarWrite::Entity(id, name.to_string(), None)));
        }
        existed
    }
    fn entity_var_names(&self, id: u32) -> Vec<String> {
        let Ok(id) = u16::try_from(id) else {
            return vec![];
        };
        let o = self.overlay.borrow();
        let mut names: std::collections::BTreeSet<String> = if o.entity_cleared.contains(&id) {
            Default::default()
        } else {
            self.ask(move |s| {
                s.quest_prox
                    .npc_vars
                    .keys()
                    .filter(|(m, _)| *m == id)
                    .map(|(_, n)| n.clone())
                    .collect()
            })
            .unwrap_or_default()
        };
        for ((m, k), v) in &o.entity {
            if *m == id {
                if v.is_some() {
                    names.insert(k.clone());
                } else {
                    names.remove(k);
                }
            }
        }
        names.into_iter().collect()
    }
    fn clear_entity_vars(&self, id: u32) -> bool {
        let Ok(id16) = u16::try_from(id) else {
            return false;
        };
        let had = !self.entity_var_names(id).is_empty();
        let mut o = self.overlay.borrow_mut();
        o.entity.retain(|(m, _), _| *m != id16);
        o.entity_cleared.insert(id16);
        drop(o);
        self.push(Action::Var(VarWrite::EntityClear(id16)));
        had
    }
    fn zone_var(&self, name: &str) -> Option<String> {
        {
            let o = self.overlay.borrow();
            if let Some(w) = o.zone.get(name) {
                return w.clone();
            }
            if o.zone_cleared {
                return None;
            }
        }
        let name = name.to_string();
        self.ask(move |s| s.quest_prox.zone_vars.get(&name).cloned())
            .flatten()
    }
    fn set_zone_var(&self, name: &str, value: &str) {
        self.overlay
            .borrow_mut()
            .zone
            .insert(name.to_string(), Some(value.to_string()));
        self.push(Action::Var(VarWrite::Zone(
            name.to_string(),
            Some(value.to_string()),
        )));
    }
    fn delete_zone_var(&self, name: &str) -> bool {
        let existed = self.zone_var(name).is_some();
        self.overlay
            .borrow_mut()
            .zone
            .insert(name.to_string(), None);
        self.push(Action::Var(VarWrite::Zone(name.to_string(), None)));
        existed
    }
    fn clear_zone_vars(&self) -> bool {
        let had = !self.zone_var_names().is_empty();
        let mut o = self.overlay.borrow_mut();
        o.zone.clear();
        o.zone_cleared = true;
        drop(o);
        self.push(Action::Var(VarWrite::ZoneClear));
        had
    }
    fn zone_var_names(&self) -> Vec<String> {
        let o = self.overlay.borrow();
        let mut names: std::collections::BTreeSet<String> = if o.zone_cleared {
            Default::default()
        } else {
            self.ask(|s| s.quest_prox.zone_vars.keys().cloned().collect())
                .unwrap_or_default()
        };
        for (k, v) in &o.zone {
            if v.is_some() {
                names.insert(k.clone());
            } else {
                names.remove(k);
            }
        }
        names.into_iter().collect()
    }
    fn instance_call(&self, call: eq_quest_lua::InstanceCall) -> u32 {
        self.instances.call(call)
    }
    fn client_inv_has_lore_group(&self, id: u32, loregroup: u32, wh: u8) -> i32 {
        self.ask(move |s| {
            s.entity.clients.get(&(id as u16)).map_or(-1, |c| {
                i32::from(c.items.inv.has_item_by_lore_group(loregroup, wh))
            })
        })
        .unwrap_or(-1)
    }
    fn client_inv_has_item(&self, id: u32, item_id: u32, quantity: u8, wh: u8) -> i32 {
        // a client that left meanwhile is a null Lua_Inventory: 0
        self.ask(move |s| {
            s.entity.clients.get(&(id as u16)).map_or(0, |c| {
                i32::from(c.items.inv.has_item(item_id, quantity, wh))
            })
        })
        .unwrap_or(0)
    }
    fn client_bind(&self, id: u32, index: u32) -> Option<(u32, [f32; 4])> {
        // fixed vs C++: an index past the 5 binds reads nothing (upstream reads past m_pp.binds)
        self.ask(move |s| {
            let c = s.entity.clients.get(&(id as u16))?;
            let b = { c.pp.binds }.get(index as usize).copied()?;
            Some((b.zone_id, [b.x, b.y, b.z, b.heading]))
        })
        .flatten()
    }
    fn zone_row_field(
        &self,
        zone_id: u32,
        version: i32,
        slot: u8,
        name: &str,
    ) -> Option<eq_quest_lua::ItemVal> {
        let name = name.to_string();
        self.ask(move |s| {
            let row = s.store.zone_with_fallback(&s.rules, zone_id, version);
            crate::quest_zone_rows::row_field(row, &name, slot)
        })
        .flatten()
    }
    fn zone_safe_coords(&self, zone_id: u32, version: i32) -> [f32; 4] {
        self.ask(move |s| s.store.safe_coordinates(&s.rules, zone_id, version))
            .unwrap_or_default()
    }
    fn zone_id_by_name(&self, name: &str) -> u32 {
        let name = name.to_string();
        self.ask(move |s| s.store.zone_id(&name)).unwrap_or(0)
    }
    fn zone_short_name_by_id(&self, zone_id: u32) -> Option<String> {
        self.ask(move |s| s.store.zone_name(zone_id).map(str::to_string))
            .flatten()
    }
    fn zone_weather(&self) -> i32 {
        self.ask(|s| s.zone.as_ref().map_or(0, |z| i32::from(z.zone_weather)))
            .unwrap_or(0)
    }
    fn zone_long_name_by_id(&self, zone_id: u32) -> Option<String> {
        self.ask(move |s| s.store.zone_long_name(zone_id).map(str::to_string))
            .flatten()
    }
    fn expedition_call(&self, call: eq_quest_lua::ExpCall) -> eq_quest_lua::ExpReply {
        let party = match &call {
            eq_quest_lua::ExpCall::Create { character_name, .. }
            | eq_quest_lua::ExpCall::CreateFromTemplate { character_name, .. } => {
                let name = character_name.clone();
                self.ask(move |s| s.dz_party(&name))
            }
            _ => None,
        };
        let info_of = match &call {
            eq_quest_lua::ExpCall::Info(id) => Some(*id),
            _ => None,
        };
        let (mut reply, actions) = self.instances.expedition(call, party);
        // HasLockout and the other lockout getters ask the zone's own list, which may be ahead of the rows
        // (C++ reads memory only: a failed read is answered from the zone's copy too)
        if let Some(id) = info_of
            && let Some(Some(mine)) =
                self.ask(move |s| s.dzs.get(&id).map(crate::quest_instances::dz_info))
        {
            match reply.info.as_mut() {
                Some(info) => {
                    info.lockouts = mine.lockouts;
                    info.lockout_secs = mine.lockout_secs;
                }
                None => reply.info = Some(mine),
            }
        }
        for a in actions {
            self.act(a);
        }
        reply
    }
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
        if let Ok(t) = self.tx.lock() {
            let _ = t.send(Req::SetModValues(values));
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

impl Server {
    /// Quest directories as PathManager::GetQuestPaths: server.directories.quests under the server path.
    fn quest_paths(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        (
            vec![self.cfg.dir.join(&self.cfg.quest_dir)],
            vec![self.cfg.dir.join(&self.cfg.lua_module_dir)],
        )
    }

    /// Quest engine for the zone (Zone::Init -> parse->ReloadQuests). `loaded` is `is_zone_loaded`. What the
    /// init scripts ask that needs the database is left for `quest_flush`.
    pub fn quests_start(&mut self, loaded: bool) {
        let Some(z) = self.zone.as_ref() else { return };
        let (q, m) = self.quest_paths();
        let spells = self.spells.valid();
        let backend = crate::quest_instances::InstanceCfg {
            db: self.db.clone(),
            rules: self.rules.clone(),
            zones: self
                .store
                .zones
                .iter()
                .map(|z| (z.short_name.clone(), z.zoneidnumber as u32))
                .collect(),
        };
        let quests = Quests::unloaded(
            q,
            m,
            &z.short_name,
            z.instance_version as u32,
            spells,
            self.quest_rules(),
            (z.zone_id, z.instance_id, z.long_name.clone()),
            self.hooks.lua_extension(),
            self.metrics.clone(),
            Some(backend),
        );
        quests.set_watch(self.cfg.quest_watch);
        quests.set_own_event_names(self.hooks.lua_own_event_names());
        if !loaded {
            quests.set_loaded(false);
        }
        let bridge = quests.mod_bridge();
        self.quests = Some(quests);
        self.quests_load(false);
        // PathManager: m_lua_mods_path = resolve_path("mods"), next to the server
        if let Some(q) = &self.quests {
            q.set_mods_dir(Some(self.cfg.dir.join("mods")));
        }
        std::sync::Arc::make_mut(&mut self.rules.formula).mods =
            eq_formulas::mods::Mods(Some(bridge));
    }

    /// `parse->ReloadQuests(reset_timers)`: the init scripts, and the encounters they load, act on this zone while
    /// they run. What needs the database is left for `quest_flush`. Returns the load errors.
    pub fn quests_load(&mut self, reset_timers: bool) -> Vec<String> {
        // the init scripts read the clock and the doors too
        self.snap_doors();
        let Some(q) = self.quests.take() else {
            return vec![];
        };
        let (errors, actions) = q.load(Some(self), reset_timers);
        if self.quests.is_none() {
            self.quests = Some(q);
        }
        self.quest_apply(actions);
        errors
    }

    pub(crate) fn quests_set_loaded(&self, loaded: bool) {
        if let Some(q) = self.quests.as_ref() {
            q.set_loaded(loaded);
        }
    }

    /// Hot reload (`#reload quests`): the engine thread keeps running, so quest timers and pending
    /// work survive; the scripts and the Lua state start fresh. Returns the load errors.
    pub fn quests_reload(&mut self) -> Vec<String> {
        self.quests_load(false)
    }

    /// Hot reload of one quest script file. Returns the load errors.
    pub fn quests_reload_file(&mut self, file: PathBuf) -> Vec<String> {
        self.quests
            .as_ref()
            .map(|q| q.reload_file(file))
            .unwrap_or_default()
    }

    /// The zone ends (or restarts): the engine thread stops with its Lua state.
    pub fn quests_stop(&mut self) {
        self.quests = None;
        std::sync::Arc::make_mut(&mut self.rules.formula).mods = eq_formulas::mods::Mods(None);
        self.quest_pending.clear();
        // the spawns that were queued with it are not made either
        if let Ok(mut r) = self.entity.reserved.lock() {
            r.clear();
        }
    }

    /// QuestParserCollection::EventNPC. `init` is the other party (`e.other`), `extra` the C++
    /// extra_pointers (death: corpse, killed npc). Returns the event's result (0 = none).
    /// One event on the script thread, its questions about the zone answered from `self` meanwhile (the
    /// quest engine is lent out for the call, so the answers may change the zone: rolls, numhits).
    fn quest_call(&mut self, make: impl FnOnce(Sender<Back>) -> Req) -> Reply {
        let Some(q) = self.quests.take() else {
            return Reply {
                ret: 0,
                actions: vec![],
            };
        };
        let r = q.call_on(Some(self), make);
        if self.quests.is_none() {
            self.quests = Some(q);
        }
        r
    }

    /// A mob of a mod hook's event table (nil when it is gone).
    pub(crate) fn mod_mob(&self, id: u16) -> eq_quest_lua::ModVal {
        eq_quest_lua::ModVal::Mob(self.mob_entref(id).unwrap_or(EntRef {
            id: 0,
            kind: EntKind::Null,
        }))
    }

    /// `LuaParser::<hook>` (lua_mod.cpp): the Lua mods that define `hook` run with the event table `e`;
    /// `mobs` are the entities it names. None when no mod defines the hook (the zone's own code runs).
    pub(crate) fn mod_hook(
        &mut self,
        hook: &'static str,
        mobs: &[u16],
        e: impl FnOnce(&Server) -> Vec<(&'static str, eq_quest_lua::ModVal)>,
    ) -> Option<eq_quest_lua::ModOut> {
        if !self.quests.as_ref()?.has_mod_hook(hook) {
            return None;
        }
        let e = e(self);
        let mut snap = self.snap_begin();
        for &m in mobs {
            self.snap_add(&mut snap, u32::from(m));
        }
        let out = Arc::new(Mutex::new(eq_quest_lua::ModOut::default()));
        let o = out.clone();
        let r = self.quest_call(|reply| Req::ModHook {
            hook,
            e,
            out: o,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        let out = out.lock().map(|o| o.clone()).unwrap_or_default();
        Some(out)
    }

    /// `parse->EventBot(event, bot, init, data, extra_data, &items)` with the items the event carries (the trade
    /// slots of EVENT_TRADE with null where empty, the item of EVENT_EQUIP_ITEM_BOT / EVENT_UNEQUIP_ITEM_BOT).
    pub(crate) fn quest_event_bot_items(
        &mut self,
        event: Event,
        bot: u16,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        items: Vec<Option<ItemInfo>>,
    ) -> i32 {
        if self.quests.is_none() {
            return 0;
        }
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(bot));
        if let Some(i) = init {
            self.snap_add(&mut snap, i.id);
        }
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::Bot {
            event,
            npc: u32::from(bot),
            init,
            data,
            extra_data,
            extra: vec![],
            items,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    pub fn quest_event_npc(
        &mut self,
        event: Event,
        npc: u16,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra: &[EntRef],
    ) -> i32 {
        self.quest_event_npc_with(event, npc, None, init, data, extra_data, extra)
    }

    /// `quest_event_npc` for an NPC that is not in the NPC list (anymore): `known` is its state and whether a corpse was made
    /// for it (see `dying_info`).
    #[allow(clippy::too_many_arguments)]
    pub fn quest_event_npc_with(
        &mut self,
        event: Event,
        npc: u16,
        known: Option<(&Npc, bool)>,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra: &[EntRef],
    ) -> i32 {
        if self.quests.is_none() {
            return 0;
        };
        // no Lua handler can run for these two (`ConvertLuaEvent`): not worth the snapshot and the thread
        if matches!(event, Event::Aggro | Event::Attack) && !self.hooks.lua_own_event_names() {
            return 0;
        }
        // No handler for this NPC type (`HasQuestSub`): not worth the snapshot and the round trip.
        // Not for bots and mercs (their own scripts) nor the ids `has_quest_sub` and dispatch convert.
        let npc_type = known
            .map(|k| k.0)
            .filter(|n| n.id == npc)
            .or_else(|| self.entity.npcs.get(&npc))
            .filter(|n| n.bot.is_none() && n.merc.is_none() && event.lua_event() == event)
            .map(|n| n.npc_type.npc_id);
        if let (Some(t), Some(q)) = (npc_type, &self.quests)
            && q.cached_npc_sub(t, event) == Some(false)
        {
            return self.skip_event();
        }
        let mut snap = self.snap_begin();
        // (`known` can be another NPC than the event's: the zone controller hears of a dying one)
        if known.is_none_or(|(n, _)| n.id != npc) {
            self.snap_add(&mut snap, npc as u32);
        }
        if let Some(i) = init {
            self.snap_add(&mut snap, i.id);
        }
        for e in extra {
            self.snap_add(&mut snap, e.id);
        }
        // last: a dying NPC's corpse has its entity id, and the script's `self` is the NPC
        if let Some((n, corpse)) = known {
            snap.insert(u32::from(n.id), self.dying_info(n, corpse));
        }
        let (data, extra_v) = (data.to_string(), extra.to_vec());
        // a bot's events are `parse->EventBot`: `bot.lua`, not the NPC scripts
        // (the zone controller's event knows the dying NPC without being about its own scripts)
        let known_npc = known.map(|k| k.0).filter(|n| n.id == npc);
        let is_bot = known_npc
            .or_else(|| self.entity.npcs.get(&npc))
            .is_some_and(|n| n.bot.is_some());
        // a merc's are `parse->EventMerc`: `merc.lua` (a merc is never `IsBot()`)
        let is_merc = !is_bot
            && known_npc
                .or_else(|| self.entity.npcs.get(&npc))
                .is_some_and(|n| n.merc.is_some());
        // set before the call: what the script says goes out while it still runs
        let departed = known_npc.map(|n| {
            let name = clean_mob_name(&String::from_utf8_lossy(&n.name));
            (npc, name, [n.position[0], n.position[1], n.position[2]])
        });
        let before = std::mem::replace(&mut self.quest_prox.departed, departed);
        let r = if is_merc {
            self.quest_call(|reply| Req::Merc {
                event,
                npc: npc as u32,
                init,
                data,
                extra_data,
                extra: extra_v,
                snap,
                reply,
            })
        } else if is_bot {
            self.quest_call(|reply| Req::Bot {
                event,
                npc: npc as u32,
                init,
                data,
                extra_data,
                extra: extra_v,
                items: vec![],
                snap,
                reply,
            })
        } else {
            self.quest_call(|reply| Req::Npc {
                event,
                npc: npc as u32,
                init,
                data,
                extra_data,
                extra: extra_v,
                trade: None,
                snap,
                reply,
            })
        };
        self.quest_apply(r.actions);
        self.quest_prox.departed = before;
        // asked after the event ran, so the scripts load in an event
        if let (Some(t), Some(q)) = (npc_type, &self.quests) {
            q.npc_has_sub_cached(t, event, || self.snap_begin());
        }
        r.ret
    }

    /// EVENT_LOOT_ZONE of the zone controller NPC `npc`: `looter` takes `item` from `corpse`.
    pub(crate) fn quest_event_npc_loot_zone(
        &mut self,
        npc: u16,
        looter: u16,
        data: &str,
        item: eq_quest_lua::ItemInfo,
        corpse: EntRef,
    ) -> i32 {
        if self.quests.is_none() {
            return 0;
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(npc));
        self.snap_add(&mut snap, u32::from(looter));
        self.snap_add(&mut snap, corpse.id);
        let init = Some(EntRef::client(u32::from(looter)));
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::NpcLootZone {
            npc: u32::from(npc),
            init,
            data,
            item,
            corpse,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    /// EVENT_LOOT_ADDED: `NPC::AddLootDrop` put an item on the NPC (already in the NPC list)
    pub(crate) fn quest_event_loot_added(
        &mut self,
        npc: u16,
        item_id: u32,
        charges: u16,
        augs: [u32; 6],
    ) {
        let Some(q) = self.quests.as_ref() else {
            return;
        };
        let type_id = self.entity.npcs.get(&npc).map_or(0, |n| n.npc_type.npc_id);
        let has = q.npc_has_sub_cached(type_id, Event::LootAdded, || {
            let mut snap = self.snap_begin();
            self.snap_add(&mut snap, u32::from(npc));
            snap
        });
        if !has {
            return;
        }
        let Some(data) = self.get_item(item_id) else {
            return;
        };
        let item = eq_quest_lua::ItemInfo {
            id: item_id,
            charges: i32::from(charges),
            name: crate::item_data::ItemDataExt::name(&*data),
            stackable: data.Stackable != 0,
            ext: None,
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(npc));
        let r = self.quest_call(|reply| Req::NpcLoot {
            npc: u32::from(npc),
            item,
            augments: augs,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
    }

    /// EVENT_TRADE: `from` handed `trade` to the NPC.
    pub fn quest_event_trade(&mut self, npc: u16, from: u16, trade: TradeData) -> i32 {
        if self.quests.is_none() {
            return 0;
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(npc));
        self.snap_add(&mut snap, u32::from(from));
        let r = self.quest_call(|reply| Req::Npc {
            event: Event::Trade,
            npc: npc as u32,
            init: Some(EntRef::client(from as u32)),
            data: String::new(),
            extra_data: 0,
            extra: vec![],
            trade: Some(trade),
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    /// QuestParserCollection::EventPlayer.
    /// The quest events a client function queued (AA points and AA experience gained)
    /// The experience gain message of `Client::SetEXP`: with `Character:ShowExpValues` the amounts
    /// (1) and the percent of the level (2), else the stock string (party, raid, hot zone bonus).
    pub(crate) fn send_exp_message(&mut self, id: u16) {
        const GAIN_XP: u32 = 138;
        const GAIN_GROUPXP: u32 = 139;
        const GAIN_RAIDEXP: u32 = 5085;
        const CHAT_EXPERIENCE: u32 = 334;
        let Some((exp, aa)) = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.combat.exp_gain.take())
        else {
            return;
        };
        let show = self.rules.i("Character:ShowExpValues");
        let hotzone = self.zone.as_ref().is_some_and(|z| z.is_hotzone);
        let name = self.name_of(id);
        let grouped = self
            .groups
            .get_group_by_client_name(&name)
            .is_some_and(|g| g.count() > 1);
        let raided = self.raid_of_client(id).is_some();
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        let r = &self.rules.formula;
        let f = self.rules.f();
        let level_exp = f
            .exp_for_level(&m, r, u16::from(c.level) + 1)
            .saturating_sub(f.exp_for_level(&m, r, u16::from(c.level)));
        let exp_percent = exp as f32 / level_exp.max(1) as f32 * 100.0;
        let aa_percent = aa as f32 / self.rules.i("AA:ExpPerPoint").max(1) as f32 * 100.0;
        let (amount, percent) = exp_amount_texts(show, exp, aa, exp_percent, aa_percent);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let (kind, text) = if grouped {
            ("party ", "You gain party experience (with a bonus)!")
        } else if raided {
            ("raid ", "You gained raid experience (with a bonus)!")
        } else {
            ("", "You gain experience (with a bonus)!")
        };
        if show > 0 {
            c.message(
                CHAT_EXPERIENCE,
                &format!("You have gained {amount} {kind}experience! {percent}"),
            );
        } else if hotzone {
            c.message(CHAT_EXPERIENCE, text);
        } else {
            c.message_string(
                CHAT_EXPERIENCE,
                if grouped {
                    GAIN_GROUPXP
                } else if raided {
                    GAIN_RAIDEXP
                } else {
                    GAIN_XP
                },
            );
        }
    }

    /// `Client::SetEXP` when the experience goes down: the lose message (`Character:ShowExpValues`
    /// 1 adds the amount, 2 the percent of the level too). `span` is the experience of the level.
    pub(crate) fn send_exp_lost_message(&mut self, id: u16, lost: u64, span: u64) {
        const CHAT_YELLOW: u32 = 15;
        let show = self.rules.i("Character:ShowExpValues");
        let pct = lost as f32 / span.max(1) as f32 * 100.0;
        let text = if show == 1 && lost > 0 {
            format!("You have lost {lost} experience.")
        } else if show == 2 && lost > 0 {
            format!("You have lost {lost} experience. ({pct:.3}%)")
        } else {
            "You have lost experience.".to_string()
        };
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(CHAT_YELLOW, &text);
        }
    }

    pub(crate) fn flush_client_events(&mut self, client: u16) {
        self.send_exp_message(client);
        if let Some(c) = self.entity.clients.get_mut(&client) {
            let points = std::mem::take(&mut c.combat.aa_points_gained);
            if points > 0 && self.rules.b("QueryServ:PlayerLogAARate") {
                let q = aa_rate_query(c.character_id, points);
                self.qs_send_query(&q);
            }
        }
        let events = self
            .entity
            .clients
            .get_mut(&client)
            .map(|c| std::mem::take(&mut c.pending_events))
            .unwrap_or_default();
        for (event, data) in events {
            self.quest_event_player(event, client, &data);
        }
    }

    pub fn quest_event_player(&mut self, event: Event, client: u16, data: &str) -> i32 {
        self.quest_event_player_with(event, client, data, None, None)
    }

    /// EventPlayer with the extra pointers some events carry (loot: item and corpse, click door: the door).
    pub fn quest_event_player_with(
        &mut self,
        event: Event,
        client: u16,
        data: &str,
        item: Option<ItemInfo>,
        other: Option<EntRef>,
    ) -> i32 {
        self.quest_event_player_ex(event, client, data, 0, item, other)
    }

    /// EventPlayer with the event's `extra_data` (the recipe id of a combine) and extra pointers.
    pub fn quest_event_player_ex(
        &mut self,
        event: Event,
        client: u16,
        data: &str,
        extra_data: u32,
        item: Option<ItemInfo>,
        other: Option<EntRef>,
    ) -> i32 {
        self.quest_event_player_items(event, client, data, extra_data, item, other, vec![])
    }

    /// A skipped event sends no snapshot, but a Lua mod hook still reads the clock and doors of the last one.
    fn skip_event(&self) -> i32 {
        let mods = |q: &Quests| q.mod_hooks.lock().is_ok_and(|m| !m.is_empty());
        if self.quests.as_ref().is_some_and(mods) {
            self.snap_doors();
        }
        0
    }

    /// [`quest_event_player_ex`](Self::quest_event_player_ex) with the further items of an augment event.
    #[allow(clippy::too_many_arguments)]
    pub fn quest_event_player_items(
        &mut self,
        event: Event,
        client: u16,
        data: &str,
        extra_data: u32,
        item: Option<ItemInfo>,
        other: Option<EntRef>,
        extra_items: Vec<ItemInfo>,
    ) -> i32 {
        // no player handler for it: not worth the snapshot and the round trip
        if self.quests.as_ref().is_none_or(|q| {
            q.cached_player_sub(event) == Some(false)
                && !(event == Event::Command && q.is_script_command(data))
        }) {
            return self.skip_event();
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(client));
        if let Some(o) = other {
            self.snap_add(&mut snap, o.id);
        }
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::Player {
            event,
            client: client as u32,
            data,
            extra_data,
            item,
            other,
            extra_items,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        if let Some(q) = &self.quests {
            q.learn_player_sub(event);
        }
        r.ret
    }

    /// A dying NPC as the death events see it (the C++ death code, attack.cpp): its hate list is wiped (`WipeHateList()` runs in both
    /// branches, so it is not engaged either), and when a corpse was made it is out of `npc_list` with its id zeroed
    /// (`RemoveNPC` + `SetID(0)`, the corpse branch only; a pet, a swarm pet, a merchant or an NPC killed by an NPC keeps both).
    fn dying_info(&self, n: &Npc, corpse: bool) -> EntInfo {
        let mut info = self.npc_info(n);
        info.id_zeroed = corpse;
        if corpse {
            // `e.corpse` shares the id: it answers to the corpse's name
            let name = crate::death::corpse_name(n, b'`');
            info.corpse_name = String::from_utf8_lossy(&name).into_owned();
        }
        info.hate_list.clear();
        info.hate_entries.clear();
        info.engaged = false;
        info
    }

    /// `parse->ZoneHasQuestSub(event)` and `parse->EventZone(event, zone, data, extra_data, args)`: the
    /// zone script's result (0 when there is no script). The entities the args name are put in the
    /// snapshot.
    pub(crate) fn quest_event_zone(
        &mut self,
        event: Event,
        data: &str,
        extra_data: u32,
        args: eq_quest_lua::ZoneArgs,
    ) -> i32 {
        self.quest_event_zone_with(event, data, extra_data, args, None)
    }

    /// [`quest_event_zone`](Self::quest_event_zone) for an NPC that is not in the NPC list (a dying
    /// one): `known` is its state.
    pub(crate) fn quest_event_zone_with(
        &mut self,
        event: Event,
        data: &str,
        extra_data: u32,
        args: eq_quest_lua::ZoneArgs,
        known: Option<(&Npc, bool)>,
    ) -> i32 {
        let Some(q) = self.quests.as_ref() else {
            return 0;
        };
        if !q.zone_has_sub(event) {
            return 0;
        }
        let mut snap = self.snap_begin();
        for r in [args.other, args.corpse, args.killed].into_iter().flatten() {
            self.snap_add(&mut snap, r.id);
        }
        if let Some((n, corpse)) = known {
            snap.insert(u32::from(n.id), self.dying_info(n, corpse));
        }
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::Zone {
            event,
            data,
            extra_data,
            args,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    /// `parse->SpellHasQuestSub(spell_id, event)`.
    pub(crate) fn quest_spell_has_sub(&self, spell_id: u16, event: Event) -> bool {
        self.quests
            .as_ref()
            .is_some_and(|q| q.spell_has_sub(u32::from(spell_id), event))
    }

    /// `parse->EventSpell(event, mob, client, spell_id, data, 0)`: `target` is the mob the event is
    /// about (the client of the client events, the NPC of the NPC ones).
    pub(crate) fn quest_event_spell(
        &mut self,
        event: Event,
        target: u16,
        spell_id: u16,
        data: &str,
    ) -> i32 {
        // what a test reads to tell the BOT events from the NPC ones (both run the same script handler)
        #[cfg(test)]
        RAISED_SPELL_EVENTS.with(|v| v.borrow_mut().push(event));
        if self.quests.is_none() {
            return 0;
        };
        let target = if self.entity.clients.contains_key(&target) {
            EntRef::client(u32::from(target))
        } else {
            EntRef::npc(u32::from(target))
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, target.id);
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::Spell {
            event,
            target,
            spell_id: u32::from(spell_id),
            data,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    /// QuestManager::Process (timers), once per zone loop pass.
    pub async fn quest_process(&mut self) {
        self.quest_poll_state_events();
        for (client, mob, tasks, ignore_cooldown) in
            std::mem::take(&mut self.pending_task_selectors)
        {
            // TaskQuestSetSelector's cooldown comes before SharedTaskSelector's checks
            let cooling = !ignore_cooldown && self.has_task_request_cooldown(client);
            if !cooling && self.shared_task_member_has_task(client).await {
                continue;
            }
            self.prefetch_shared_task_levels(client).await;
            self.handle_task_quest_set_selector(client, mob, &tasks, ignore_cooldown);
        }
        // STimerList: each signal whose time has come goes to every NPC of its type
        // (EntityList::SignalMobsByNPCID), in the order the scripts sent them
        if !self.signal_timers.is_empty() {
            let now = std::time::Instant::now();
            let (due, wait): (Vec<_>, Vec<_>) =
                self.signal_timers.drain(..).partition(|t| t.0 <= now);
            self.signal_timers = wait;
            for (_, npc_type, signal) in due {
                let mut ids: Vec<u16> = self
                    .entity
                    .npcs
                    .values()
                    .filter(|n| n.npc_type.npc_id == npc_type)
                    .map(|n| n.id)
                    .collect();
                ids.sort_unstable();
                for id in ids {
                    self.quest_event_npc(Event::Signal, id, None, &signal.to_string(), 0, &[]);
                }
            }
        }
        if self.quests.as_ref().is_some_and(|q| q.timer_due()) {
            // the timers that fire name their own mobs: the script thread asks for them
            let snap = self.snap_begin();
            if self.quests.is_some() {
                let r = self.quest_call(|reply| Req::Timers { snap, reply });
                self.quest_apply(r.actions);
            }
        }
        self.quest_flush().await;
    }

    /// A mob left the zone: its quest timers go (QuestManager drops timers of missing mobs).
    pub fn quest_mob_removed(&mut self, id: u16) {
        self.quest_prox_removed(id);
        // (also for a mob without timers: its entity variables go with it)
        if let Some(q) = self.quests.as_ref()
            && let Ok(t) = q.tx.lock()
        {
            let _ = t.send(Req::StopTimers(id as u32));
        }
    }

    /// A client got a new entity id (its death; the corpse keeps the old one): what the quest side keeps
    /// for it by id follows it.
    pub(crate) fn quest_client_rekeyed(&mut self, old: u16, new: u16) {
        self.quest_prox_rekey(old, new);
        self.handin_rekey(old, new);
        if let Some(q) = self.quests.as_ref()
            && let Ok(t) = q.tx.lock()
        {
            let _ = t.send(Req::RekeyClient(u32::from(old), u32::from(new)));
        }
    }

    /// Does what a script asked for. Chat lines go out now; items need the database, so they wait
    /// for `quest_flush` (the events fire from synchronous code too, e.g. NPC spawn).
    pub(crate) fn quest_apply(&mut self, actions: Vec<Action>) {
        let promised = self.entity.pending_npcs();
        let pending = |id: u32| promised.iter().any(|&(p, _)| u32::from(p) == id);
        for a in actions {
            match a {
                // said by (or to) an NPC still being made: it waits behind the spawn, and the chat after it waits
                // too, so the lines keep their order
                Action::Say(id, _)
                | Action::Emote(id, _)
                | Action::Shout(id, _)
                | Action::Message(id, ..)
                    if pending(id) || self.quest_pending.iter().any(Action::is_chat) =>
                {
                    // the NPC of a death event is gone by the flush: its line waits under its name
                    let departed = (self.quest_prox.departed.as_ref())
                        .filter(|d| u32::from(d.0) == id && !matches!(a, Action::Message(..)));
                    self.quest_pending.push(match departed {
                        Some(d) => {
                            let listeners = self.quest_prox.departed_listeners.clone();
                            Action::Left(Box::new((d.clone(), a, listeners)))
                        }
                        None => a,
                    })
                }
                // GENERIC_SAY / GENERIC_EMOTE through MessageCloseString(dist 200, type 10)
                Action::Var(w) => match w {
                    VarWrite::Entity(id, name, Some(v)) => {
                        self.quest_prox.npc_vars.insert((id, name), v);
                    }
                    VarWrite::Entity(id, name, None) => {
                        self.quest_prox.npc_vars.remove(&(id, name));
                    }
                    VarWrite::EntityClear(id) => {
                        self.quest_prox.npc_vars.retain(|(m, _), _| *m != id);
                    }
                    VarWrite::Zone(name, Some(v)) => {
                        self.quest_prox.zone_vars.insert(name, v);
                    }
                    VarWrite::Zone(name, None) => {
                        self.quest_prox.zone_vars.remove(&name);
                    }
                    VarWrite::ZoneClear => self.quest_prox.zone_vars.clear(),
                },
                // Lua_Door: what a script changes about a door is there for the click that raised the event.
                // (The save is async and waits; what follows it waits too, so it saves what C++ saves. So does
                // eq.create_door, and EntityList::CreateDoor reads the doors again: a change after it waits, or is lost.)
                Action::Do(HostAction::DoorOp { door_id, op })
                    if op != eq_quest_lua::DoorOp::CreateDatabaseEntry
                        && !self.quest_pending.iter().any(|p| match p {
                            Action::Do(HostAction::DoorOp {
                                door_id: d,
                                op: eq_quest_lua::DoorOp::CreateDatabaseEntry,
                            }) => *d == door_id,
                            p => matches!(p, Action::Do(HostAction::CreateDoor { .. })),
                        }) =>
                {
                    self.quest_door_op(door_id, op)
                }
                Action::Say(id, msg) => {
                    if self.rules.b("Chat:QuestDialogueUsesDialogueWindow") {
                        self.say_in_dialogue_windows(id as u16, &msg);
                    } else {
                        self.mob_message_close(id as u16, 200.0, 10, 1032, &msg);
                    }
                }
                // Mob::Emote: GENERIC_EMOTE to the clients within 200
                Action::Emote(id, msg) => self.mob_message_close(id as u16, 200.0, 10, 1036, &msg),
                // Mob::Shout: GENERIC_SHOUT to every client
                // EntityList::MessageString (Mob::Shout: GENERIC_SHOUT to every client)
                Action::Shout(id, msg) => {
                    let name = self.mob_clean_name(id as u16);
                    let args: [&[u8]; 2] = [name.as_bytes(), msg.as_bytes()];
                    // GENERIC_SHOUT through MessageString: every client, Chat::Shout
                    for c in self.entity.clients.values_mut() {
                        c.message_string_args(262, 1034, &args);
                    }
                }
                Action::Message(id, ty, msg) => {
                    // Mob::Message of a client with Chat:QuestDialogueUsesDialogueWindow: a dialogue window
                    if self.rules.b("Chat:QuestDialogueUsesDialogueWindow")
                        && self.entity.clients.contains_key(&(id as u16))
                    {
                        self.dialogue_window(id as u16, &msg);
                    } else if let Some(c) = self.entity.clients.get_mut(&(id as u16)) {
                        c.message(ty, &msg);
                    }
                }
                Action::TaskSelector {
                    client_id,
                    mob_id,
                    tasks,
                    ignore_cooldown,
                } => {
                    // a shared task list waits for the request's levels from the database (quest_process);
                    // the others open now
                    let shared = tasks.iter().any(|&t| {
                        self.tasks
                            .get_task(t)
                            .is_some_and(|k| k.type_ == crate::tasks::TaskType::Shared)
                    });
                    if shared {
                        self.pending_task_selectors.push((
                            client_id as u16,
                            mob_id as u16,
                            tasks,
                            ignore_cooldown,
                        ));
                    } else {
                        self.handle_task_quest_set_selector(
                            client_id as u16,
                            mob_id as u16,
                            &tasks,
                            ignore_cooldown,
                        )
                    }
                }
                Action::AddExp(..)
                | Action::Summon(..)
                | Action::Do(_)
                | Action::AssignTask { .. }
                | Action::SpeakWith(..)
                | Action::DzWritten(..)
                | Action::DzLockoutRows(..)
                | Action::Left(..) => self.quest_pending.push(a),
            }
        }
    }

    /// A line `id` said that still waits behind a spawn outlives `id` (the C++ said it at once): it keeps its place
    /// in the queue, with the name and position `id` leaves from.
    pub(crate) fn quest_keep_lines_of(&mut self, id: u16) {
        let pos = (self.entity.npcs.get(&id).map(|n| n.position))
            .or_else(|| self.entity.clients.get(&id).map(|c| c.position));
        let Some(p) = pos else {
            return;
        };
        let name = self.mob_clean_name(id);
        // asked now: the targets are cleared before the flush
        let listeners = self.dialogue_listeners(id, [p[0], p[1], p[2]]);
        for a in &mut self.quest_pending {
            if matches!(a, Action::Say(who, _) | Action::Shout(who, _) | Action::Emote(who, _)
                if *who == u32::from(id))
            {
                let line = std::mem::replace(a, Action::Var(VarWrite::ZoneClear));
                let from = (id, name.clone(), [p[0], p[1], p[2]]);
                *a = Action::Left(Box::new((from, line, listeners.clone())));
            }
        }
    }

    pub(crate) fn mob_clean_name(&self, id: u16) -> String {
        if let Some((_, name, _)) = self.quest_prox.departed.as_ref().filter(|d| d.0 == id) {
            name.clone()
        } else if let Some(n) = self.entity.npcs.get(&id) {
            clean_mob_name(&String::from_utf8_lossy(&n.name))
        } else if let Some(c) = self.entity.clients.get(&id) {
            clean_mob_name(&String::from_utf8_lossy(&c.name))
        } else {
            String::new()
        }
    }

    /// `Mob::Say` with `Chat:QuestDialogueUsesDialogueWindow`: every client within 200 units that targets the
    /// speaker gets the text as a dialogue window, nobody else hears it.
    pub(crate) fn say_in_dialogue_windows(&mut self, talker: u16, msg: &str) {
        let Some(pos) = self
            .quest_prox
            .departed
            .as_ref()
            .filter(|d| d.0 == talker)
            .map(|(_, _, p)| [p[0], p[1], p[2], 0.0])
            .or_else(|| self.entity.npcs.get(&talker).map(|n| n.position))
            .or_else(|| self.entity.clients.get(&talker).map(|c| c.position))
        else {
            return;
        };
        let mut listeners = std::mem::take(&mut self.quest_prox.departed_listeners);
        if listeners.is_empty() {
            listeners = self.dialogue_listeners(talker, [pos[0], pos[1], pos[2]]);
        }
        for id in listeners {
            self.dialogue_window(id, msg);
        }
    }

    fn dialogue_listeners(&self, talker: u16, pos: [f32; 3]) -> Vec<u16> {
        self.entity
            .clients
            .iter()
            .filter(|(_, c)| {
                c.combat.target == Some(talker)
                    && (0..3)
                        .map(|k| (c.position[k] - pos[k]).powi(2))
                        .sum::<f32>()
                        <= 200.0 * 200.0
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// EntityList::MessageCloseString(sender, false, dist, type, string_id, clean name, msg).
    pub(crate) fn mob_message_close(
        &mut self,
        sender: u16,
        dist: f32,
        typ: u32,
        string_id: u32,
        msg: &str,
    ) {
        let departed = self.quest_prox.departed.as_ref().filter(|d| d.0 == sender);
        let pos = if let Some((_, _, p)) = departed {
            [p[0], p[1], p[2], 0.0]
        } else if let Some(n) = self.entity.npcs.get(&sender) {
            n.position
        } else if let Some(c) = self.entity.clients.get(&sender) {
            c.position
        } else {
            return;
        };
        let name = self.mob_clean_name(sender);
        let args: [&[u8]; 2] = [name.as_bytes(), msg.as_bytes()];
        let d2 = dist * dist;
        for c in self.entity.clients.values_mut() {
            let (dx, dy, dz) = (
                c.position[0] - pos[0],
                c.position[1] - pos[1],
                c.position[2] - pos[2],
            );
            if dx * dx + dy * dy + dz * dz <= d2 {
                c.message_string_args(typ, string_id, &args);
            }
        }
    }

    /// Client::AddLevelBasedExp: percent of the experience of the level (capped at `max_level`, 0 = the client's
    /// level) as quest experience, times the zone's `level_exp_mod` of the client's level with
    /// `Zone:LevelBasedEXPMods` unless `ignore_mods` (`TaskSystem:ExpRewardsIgnoreLevelBasedEXPMods` for a task
    /// reward).
    pub(crate) async fn client_add_level_based_exp(
        &mut self,
        id: u16,
        percent: u8,
        max_level: u8,
        ignore_mods: bool,
        source: u8,
    ) {
        let mod_of = |s: &Self, level: u8| {
            if s.rules.b("Zone:LevelBasedEXPMods") && !ignore_mods {
                s.zone
                    .as_ref()
                    .and_then(|z| z.level_exp_mod.get(&level))
                    .map(|e| f64::from(e.0))
                    .filter(|m| *m != 0.0)
            } else {
                None
            }
        };
        let award = self.entity.clients.get(&id).map(|c| {
            let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
            let (f, r) = (self.rules.f(), self.rules.formula_rules());
            let max = if max_level == 0 || c.level < max_level {
                u16::from(c.level)
            } else {
                u16::from(max_level)
            };
            let (hi, lo) = (f.exp_for_level(&m, r, max + 1), f.exp_for_level(&m, r, max));
            let award = u64::from(hi.wrapping_sub(lo)) * u64::from(percent.min(100)) / 100;
            (award, c.level)
        });
        if let Some((mut a, level)) = award {
            if let Some(m) = mod_of(self, level) {
                a = (a as f64 * m) as u64;
            }
            let fin = f64::from(self.rules.r("Character:FinalExpMultiplier"));
            if fin >= 0.0 {
                a = (a as f64 * fin) as u64;
            }
            // SetEXP(exp + award): the quest experience skips the kill formulas
            let total = u64::from(self.entity.clients.get(&id).map_or(0, |c| c.pp.exp)) + a;
            self.client_set_exp(id, total.min(u64::from(u32::MAX)) as u32, source)
                .await;
        }
    }

    /// Client::AddEXP(ExpSource::Quest, exp): the same path as kill experience (con 0xFF = none),
    /// then SetEXP's GAIN_XP message, the level-ups (`apply_exp`) and the evolving items (`process_evolve_exp`).
    pub(crate) async fn client_add_exp(&mut self, id: u16, exp: u32) {
        self.client_add_exp_con(id, exp, 0xFF, crate::death::EXP_SOURCE_QUEST)
            .await;
    }

    /// `Client::AddEXP(source, exp, conlevel)`: `consider` is the con level of the kill (0xFF: none).
    pub(crate) async fn client_add_exp_con(&mut self, id: u16, exp: u32, consider: u8, source: u8) {
        self.client_add_exp_rez(id, exp, consider, source, false)
            .await;
    }

    /// `Client::AddEXP(source, exp, conlevel, resexp)`
    pub(crate) async fn client_add_exp_rez(
        &mut self,
        id: u16,
        exp: u32,
        consider: u8,
        source: u8,
        resexp: bool,
    ) {
        let Some(zone) = &self.zone else { return };
        let z = eq_formulas::exp::ExpZone {
            zone_exp_multiplier: zone.newzone_data.zone_exp_multiplier,
            hotzone: zone.is_hotzone,
            ..Default::default()
        };
        let Some(c) = self
            .entity
            .clients
            .get_mut(&id)
            .filter(|c| c.exp_enabled && c.data_loaded)
        else {
            crate::log!(
                Debug,
                "[Exp] client_add_exp early return: client {} not found or exp disabled/not loaded",
                id
            );
            return;
        };
        let (old_level, old_exp) = (c.level, c.pp.exp);
        if crate::death::apply_exp_rez(
            c,
            &self.combat_data,
            &self.rules,
            &zone.exp_zone(&z, c.level),
            exp as u64,
            (source, consider),
            0,
            Default::default(),
            resexp,
        ) {
            self.client_exp_changed(id, old_level, old_exp).await;
            self.process_evolve_exp(id, None).await;
            self.flush_client_events(id);
            self.client_save_character_data(id).await;
        }
    }

    /// `quest_flush` on the heap, for a caller deep in the zone boot or a command: `Box::pin` builds the future
    /// on the stack of the function it is written in, so here that frame is gone before the flush runs.
    pub(crate) fn quest_flush_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.quest_flush())
    }

    /// The scripts' item summons (Client::SummonItem): need the database, so they run here.
    pub async fn quest_flush(&mut self) {
        if let Some(a) = self.quests.as_ref().map(Quests::take_mod_actions)
            && !a.is_empty()
        {
            self.quest_apply(a);
        }
        self.trade_flush_returns().await;
        // a script's own actions may raise events (signals): a few rounds at most
        for _ in 0..8 {
            if self.quest_pending.is_empty() {
                break;
            }
            self.quest_flush_once().await;
        }
        // only now: an NPC made meanwhile must not get the id that actions still queued name
        for id in std::mem::take(&mut self.quest_failed_spawns) {
            self.entity.release_reserved(id);
            self.quest_mob_removed(id);
        }
        if self.quest_pending.is_empty() {
            self.quest_prox.stat_events.clear();
        }
    }

    async fn quest_flush_once(&mut self) {
        for a in std::mem::take(&mut self.quest_pending) {
            if let Action::Do(h) = a {
                // upstream runs an event raised by an earlier action at once (EVENT_TASK_COMPLETE, a signal): the coin
                // it gives counts for the hand-in's note, so it is done before what was not used goes back
                if matches!(h, eq_quest_lua::HostAction::ReturnHandin { .. }) {
                    for _ in 0..8 {
                        if self.quest_pending.is_empty() {
                            break;
                        }
                        Box::pin(self.quest_flush_once()).await;
                    }
                }
                Box::pin(self.quest_do(h)).await;
            } else if let Action::DzWritten(w) = a {
                let (dz, op, lockout) = *w;
                self.dz_written(&dz, &op, lockout).await;
            } else if let Action::DzLockoutRows(characters) = a {
                self.dz_lockout_written(&characters).await;
            } else if let Action::AddExp(id, exp) = a {
                self.client_add_exp(id as u16, exp).await;
            } else if let Action::Summon(id, it) = a {
                let augs = [
                    it.augments[0],
                    it.augments[1],
                    it.augments[2],
                    it.augments[3],
                    it.augments[4],
                    0,
                ];
                // to_slot -1 = SlotCursor, no ornament
                self.summon_item(
                    id as u16,
                    it.item_id,
                    it.charges,
                    augs,
                    it.attuned,
                    u16::try_from(it.to_slot)
                        .unwrap_or(crate::inventory_profile::invslot::slotCursor as u16),
                    (0, 0, 0),
                )
                .await;
            } else if let Action::AssignTask {
                client_id,
                mob_id,
                task_id,
                enforce_level_requirement,
            } = a
            {
                self.handle_assign_task(
                    client_id as u16,
                    mob_id as u16,
                    task_id,
                    enforce_level_requirement,
                )
                .await;
            } else if let Action::Left(l) = a {
                // as for the NPC of a death event: said under its name, from where it stood
                let (from, line, listeners) = *l;
                let before = self.quest_prox.departed.replace(from);
                self.quest_prox.departed_listeners = listeners;
                self.quest_apply(vec![line]);
                self.quest_prox.departed_listeners.clear();
                self.quest_prox.departed = before;
            } else if a.is_chat() {
                self.quest_apply(vec![a]);
            } else if let Action::SpeakWith(client_id, _, npc) = a
                && self.handle_task_speak_with(client_id as u16, npc).await
            {
                self.npc_do_quest_pause(npc, client_id as u16);
            }
        }
    }

    /// The EVENT_SAY of Client::ChannelMessageReceived: the player scripts, then the targeted NPC
    /// when it is within Range:Say and not engaged (EventBotMercNPC -> EventNPC).
    pub fn quest_say(&mut self, id: u16, message: &[u8], language: u8) {
        if self.quests.is_none() {
            return;
        }
        let msg = eq_db_repos::latin1_decode(message);
        self.quest_event_player(Event::Say, id, &msg);
        self.quest_proximity_say(id, &msg, language);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (pos, target) = (c.position, c.combat.target.unwrap_or(0));
        let Some(t) = self.entity.npcs.get(&target) else {
            return;
        };
        // DistanceNoZ <= Range:Say
        let range = self.rules.i("Range:Say") as f32;
        let (dx, dy) = (pos[0] - t.position[0], pos[1] - t.position[1]);
        if (dx * dx + dy * dy).sqrt() > range {
            return;
        }
        let npc_type_id = t.npc_type.npc_id;
        // an engaged NPC gets EVENT_AGGRO_SAY instead of EVENT_SAY, and nothing of the hail follow-ups
        if t.is_engaged() {
            // the handler of `EVENT_AGGRO_SAY` is `handle_npc_event_say`: it pauses the NPC too
            self.quest_say_pause(target, id, npc_type_id, Event::AggroSay);
            self.quest_event_npc(
                Event::AggroSay,
                target,
                Some(EntRef::client(id as u32)),
                &msg,
                language as u32,
                &[],
            );
            return;
        }
        self.quest_say_pause(target, id, npc_type_id, Event::Say);
        self.quest_event_npc(
            Event::Say,
            target,
            Some(EntRef::client(id as u32)),
            &msg,
            language as u32,
            &[],
        );
        self.quest_pending
            .push(Action::SpeakWith(id as u32, npc_type_id, target));
    }

    /// `handle_npc_event_say`: the NPC pauses for the speaker only when a script of it (or the global NPC
    /// script) handles the say; the task speak-with update pauses it on its own.
    fn quest_say_pause(&mut self, npc: u16, speaker: u16, npc_type_id: u32, event: Event) {
        let Some(q) = self.quests.as_ref() else {
            return;
        };
        let has = q.npc_has_sub_cached(npc_type_id, event, || {
            let mut snap = self.snap_begin();
            self.snap_add(&mut snap, u32::from(npc));
            snap
        });
        if has {
            self.npc_do_quest_pause(npc, speaker);
        }
    }

    fn killer_ref(&self, killer: Option<u16>) -> Option<EntRef> {
        killer.map(|k| {
            if self.entity.clients.contains_key(&k) {
                EntRef::client(k as u32)
            } else {
                EntRef::npc(k as u32)
            }
        })
    }

    /// EVENT_DEATH of NPC::Death: the NPC is still in the zone. A non-zero result from a script
    /// stops the death (the caller leaves the NPC alive at 0 hp, as upstream does).
    pub fn quest_npc_death(
        &mut self,
        npc: u16,
        killer: Option<u16>,
        hit: &eq_formulas::combat::DamageHitInfo,
        spell: Option<u16>,
    ) -> i32 {
        if self.quests.is_none() {
            return 0;
        }
        let k = killer.unwrap_or(0);
        // "killer damage spell skill": no corpse yet; a swing's spell is SPELL_UNKNOWN
        let spell = spell.unwrap_or(0xFFFF);
        let data = format!("{k} {} {spell} {}", hit.damage_done, hit.skill);
        // `killer_mob->GetOwnerOrSelf()` (attack.cpp:2480): a pet's kill is its owner's, the data names the pet
        let init = self.killer_ref(killer.map(|k| self.owner_or_self(k)));
        self.quest_event_npc(Event::Death, npc, init, &data, 0, &[])
    }

    /// EVENT_KILLED_MERIT of NPC::Death (`Client::GetRaidOrGroupOrSelf(true)` of the client that
    /// got the experience): the NPC's script is told about each member, data "killed". `n` is the
    /// NPC, already out of the NPC list.
    pub fn quest_npc_killed_merit(&mut self, n: &Npc, winner: u16, corpse: bool) {
        if self.quests.is_none() {
            return;
        }
        for m in self.raid_group_or_self_clients(winner) {
            self.quest_event_npc_with(
                Event::KilledMerit,
                n.id,
                Some((n, corpse)),
                Some(EntRef::client(u32::from(m))),
                "killed",
                0,
                &[],
            );
        }
    }

    /// `Client::GetRaidOrGroupOrSelf(true)`: the raid's clients in this zone, else the group's,
    /// else the client.
    pub(crate) fn raid_group_or_self_clients(&self, id: u16) -> Vec<u16> {
        let Some(name) = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
        else {
            return vec![];
        };
        let ids = |names: Vec<String>| -> Vec<u16> {
            names
                .iter()
                .filter_map(|n| self.entity.by_name(n.as_bytes()))
                .filter(|i| self.entity.clients.contains_key(i))
                .collect()
        };
        if let Some(r) = self.raids.by_member(&name) {
            return ids(r.members.iter().map(|m| m.name.clone()).collect());
        }
        if let Some(g) = self.groups.get_group_by_client_name(&name) {
            return ids(g.members.iter().map(|m| m.name.clone()).collect());
        }
        vec![id]
    }

    /// EVENT_DEATH_COMPLETE of NPC::Death: `n` is the NPC, already out of the NPC list;
    /// `corpse` the corpse entity id when one was made. `slayer` is the `owner_or_self` NPC::Death took of the killer
    /// before anything died (attack.cpp:2480): the initiator here and of EVENT_DEATH_ZONE, while the data names the killer.
    pub fn quest_npc_death_complete(
        &mut self,
        n: &Npc,
        killer: Option<u16>,
        slayer: Option<u16>,
        hit: &eq_formulas::combat::DamageHitInfo,
        corpse: Option<u16>,
        spell: Option<u16>,
    ) {
        if self.quests.is_none() {
            self.quest_mob_removed(n.id);
            return;
        }
        let k = killer.unwrap_or(0);
        // "killer damage spell skill entity combat_start combat_end damage_received healing_received"
        let r = &n.combat_record;
        let data = format!(
            "{k} {} {} {} {} {} {} {} {}",
            hit.damage_done,
            spell.unwrap_or(0xFFFF),
            hit.skill,
            n.id,
            r.start_time(),
            r.end_time(),
            r.damage_received(),
            r.healing_received()
        );
        let null = EntRef {
            id: 0,
            kind: EntKind::Null,
        };
        let extra = [
            corpse.map_or(null, |c| EntRef::corpse(c as u32)),
            EntRef::npc(n.id as u32),
        ];
        let init = self.killer_ref(slayer);
        self.quest_event_npc_with(
            Event::DeathComplete,
            n.id,
            Some((n, corpse.is_some())),
            init,
            &data,
            0,
            // the NPC's own script gets the corpse alone (`args = { corpse }`): no `e.killed`
            &extra[..1],
        );
        // EVENT_DEATH_ZONE for the zone controller NPC, which reads the dying one as `e.killed`
        if let Some(c) = self.zone_controller_for(Event::DeathZone, init) {
            let known = Some((n, corpse.is_some()));
            self.quest_event_npc_with(Event::DeathZone, c, known, init, &data, 0, &extra);
        }
        // EVENT_DEATH_ZONE: the same data for the zone script
        self.quest_event_zone_with(
            Event::DeathZone,
            &data,
            0,
            eq_quest_lua::ZoneArgs {
                other: init,
                corpse: corpse.map(|c| EntRef::corpse(u32::from(c))),
                killed: Some(EntRef::npc(u32::from(n.id))),
                ..Default::default()
            },
            Some((n, corpse.is_some())),
        );
        // the dying NPC's variables and timers end with it; what scripts set on `e.corpse` is the
        // corpse's, which has the same id
        let of_corpse: Vec<_> = self
            .quest_prox
            .npc_vars
            .iter()
            .filter(|((id, _), _)| *id == n.id)
            .filter_map(|((_, k), v)| Some((k.strip_prefix(CORPSE_VAR)?.to_string(), v.clone())))
            .collect();
        self.quest_mob_removed(n.id);
        for (k, v) in of_corpse {
            self.quest_prox.npc_vars.insert((n.id, k), v);
        }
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
pub(crate) mod tests {
    use super::*;
    use std::time::Duration;

    /// A scratch directory with one Lua mod (`mods/<name>.lua`, listed in `load_order.txt`) and an empty
    /// quest directory next to it; returns the directory.
    pub(crate) fn mods_dir(name: &str, src: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zz_luamods_{name}_{}_{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::create_dir_all(dir.join("quests")).unwrap();
        std::fs::write(dir.join("mods/load_order.txt"), format!("{name}.lua\n")).unwrap();
        std::fs::write(dir.join(format!("mods/{name}.lua")), src).unwrap();
        dir
    }

    /// The zone's quests with the mods of `mods_dir`, loaded before this returns.
    pub(crate) fn start_with_mods(s: &mut Server, dir: &std::path::Path) {
        let q = Quests::start(
            vec![dir.join("quests")],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        );
        q.set_mods_dir(Some(dir.join("mods")));
        // a request with a reply: the mods are loaded once it comes back
        assert!(q.check_scripts(vec![]).is_empty());
        std::sync::Arc::make_mut(&mut s.rules.formula).mods =
            eq_formulas::mods::Mods(Some(q.mod_bridge()));
        s.quests = Some(q);
    }

    fn npc(id: u32, name: &str, type_id: u32) -> (u32, EntInfo) {
        (
            id,
            EntInfo {
                kind: Some(EntKind::Npc),
                name: name.into(),
                hp: 50,
                level: 7,
                npc_type_id: type_id,
                type_name: name.into(),
                ..Default::default()
            },
        )
    }

    fn client(id: u32) -> (u32, EntInfo) {
        (
            id,
            EntInfo {
                kind: Some(EntKind::Client),
                name: "Tester".into(),
                level: 12,
                ..Default::default()
            },
        )
    }

    fn quests(files: &[(&str, &str)]) -> (Quests, PathBuf) {
        quests_with(files, None)
    }

    fn quests_with(
        files: &[(&str, &str)],
        metrics: Option<Arc<crate::metrics::ZoneMetrics>>,
    ) -> (Quests, PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zz_zonequests_{}_{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        for (f, body) in files {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        (
            Quests::start(
                vec![dir.clone()],
                vec![],
                "testzone",
                0,
                vec![false, false, true],
                HashMap::new(),
                (0, 0, String::new()),
                metrics,
            ),
            dir,
        )
    }

    /// Events nobody handles are skipped; a handler that appears later (a definition while running, an
    /// encounter's registration, a reload) is heard.
    #[test]
    fn a_handler_that_appears_is_heard() {
        let (mut s, c, npc) = crate::spell_effects::tests::zone_fixture();
        let script = r#"
            function event_say(e)
                if e.message == "define" then
                    function event_waypoint_arrive(e) return 5 end
                    _G.event_waypoint_depart = function(e) return 6 end
                elseif e.message == "load" then
                    eq.load_encounter("enc")
                end
            end
        "#;
        let (q, dir) = quests(&[
            ("testzone/0.lua", script),
            (
                "testzone/player.lua",
                r#"function event_say(e)
                    function event_level_up(e) return 4 end
                end"#,
            ),
            (
                "testzone/encounters/enc.lua",
                r#"function event_encounter_load(e)
                    eq.register_npc_event("enc", Event.spawn, 0, function(e) return 8 end)
                end"#,
            ),
        ]);
        s.quests = Some(q);
        let ev = |s: &mut crate::Server, e| s.quest_event_npc(e, npc, None, "1", 0, &[]);
        let skipped =
            |s: &crate::Server, e| s.quests.as_ref().unwrap().cached_npc_sub(0, e) == Some(false);
        for e in [Event::WaypointArrive, Event::WaypointDepart, Event::Spawn] {
            assert_eq!(ev(&mut s, e), 0);
            assert!(skipped(&s, e), "{e:?} is not asked again");
        }
        assert_eq!(s.quest_event_player(Event::LevelUp, c, ""), 0);
        let q = s.quests.as_ref().unwrap();
        assert_eq!(q.cached_player_sub(Event::LevelUp), Some(false));

        s.quest_event_npc(
            Event::Say,
            npc,
            Some(EntRef::client(c.into())),
            "define",
            0,
            &[],
        );
        assert_eq!(ev(&mut s, Event::WaypointArrive), 5);
        assert_eq!(ev(&mut s, Event::WaypointDepart), 6);
        s.quest_event_player(Event::Say, c, "0 define");
        assert_eq!(s.quest_event_player(Event::LevelUp, c, ""), 4);

        assert_eq!(ev(&mut s, Event::Spawn), 0);
        assert!(skipped(&s, Event::Spawn));
        s.quest_event_npc(
            Event::Say,
            npc,
            Some(EntRef::client(c.into())),
            "load",
            0,
            &[],
        );
        assert_eq!(ev(&mut s, Event::Spawn), 8);

        assert_eq!(ev(&mut s, Event::Death), 0);
        assert!(skipped(&s, Event::Death));
        std::fs::write(
            dir.join("testzone/0.lua"),
            "function event_death(e) return 7 end",
        )
        .unwrap();
        assert!(s.quests.as_ref().unwrap().reload(false).is_empty());
        assert_eq!(ev(&mut s, Event::Death), 7);

        // a skipped event still refreshes what a Lua mod hook reads
        assert_eq!(ev(&mut s, Event::WaypointArrive), 0);
        assert!(skipped(&s, Event::WaypointArrive));
        let q = s.quests.as_ref().unwrap();
        q.mod_hooks.lock().unwrap().insert("MeleeMitigation".into());
        q.doors.lock().unwrap().insert(99, Default::default());
        assert_eq!(ev(&mut s, Event::WaypointArrive), 0);
        assert!(s.quests.as_ref().unwrap().doors.lock().unwrap().is_empty());
    }

    /// Upstream looks for a missing player script again at every check, so one added without a
    /// reload is heard.
    #[test]
    fn a_player_script_added_later_is_heard() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let (q, dir) = quests(&[("testzone/0.lua", "")]);
        s.quests = Some(q);
        for _ in 0..2 {
            assert_eq!(s.quest_event_player(Event::LevelUp, c, ""), 0);
        }
        let q = s.quests.as_ref().unwrap();
        assert_eq!(q.cached_player_sub(Event::LevelUp), Some(false));
        std::fs::write(
            dir.join("testzone/player.lua"),
            "function event_level_up(e) return 4 end",
        )
        .unwrap();
        for _ in 0..2 {
            assert_eq!(s.quest_event_player(Event::LevelUp, c, ""), 4);
        }
    }

    fn npc_event(q: &Quests, event: Event, snap: Vec<(u32, EntInfo)>, data: &str) -> Reply {
        q.call(|reply| Req::Npc {
            event,
            npc: 10,
            init: Some(EntRef::client(20)),
            data: data.into(),
            extra_data: 0,
            extra: vec![],
            trade: None,
            snap: snap.into_iter().collect(),
            reply,
        })
    }

    #[test]
    fn clean_names_like_clean_mob_name() {
        assert_eq!(clean_mob_name("Guard_Tistan000"), "Guard Tistan");
        assert_eq!(clean_mob_name("#a_rat`s!"), "a rat`s");
    }

    #[test]
    fn say_event_reads_the_snapshot_and_queues_actions() {
        let (q, dir) = quests(&[(
            "testzone/Orc_Pawn.lua",
            r#"function event_say(e)
  e.self:Say("hi " .. e.other:GetName() .. " " .. e.other:GetLevel() .. " " .. e.self:GetHP())
  e.self:Shout("loud"); e.self:Emote("waves")
  e.other:Message(15, "msg"); e.other:AddEXP(5); e.other:SummonItem(1001, 3)
  return 7
end"#,
        )]);
        let r = npc_event(
            &q,
            Event::Say,
            vec![npc(10, "Orc_Pawn", 42), client(20)],
            "hello",
        );
        assert_eq!(r.ret, 7);
        assert_eq!(
            r.actions,
            vec![
                Action::Say(10, "hi Tester 12 50".into()),
                Action::Shout(10, "loud".into()),
                Action::Emote(10, "waves".into()),
                Action::Message(20, 15, "msg".into()),
                Action::AddExp(20, 5),
                Action::Summon(
                    20,
                    SummonItem {
                        item_id: 1001,
                        charges: 3,
                        augments: [0; 5],
                        attuned: false,
                        to_slot: -1
                    }
                ),
            ]
        );
        // an NPC type with no script: nothing happens
        let r = npc_event(
            &q,
            Event::Say,
            vec![npc(10, "Nobody", 43), client(20)],
            "hello",
        );
        assert_eq!((r.ret, r.actions.len()), (0, 0));
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// In `rust-server` the zone thread has a log scope of its own, and its quest thread logs as the same zone: a script's
    /// error goes to that zone's GMs, not through the process's (world's) handler to the GMs of every zone.
    #[test]
    fn a_hosted_zones_script_error_goes_to_that_zones_gms() {
        let heard = std::thread::spawn(|| {
            let ls = eq_log::instance();
            ls.enter_thread_scope(eq_log::Platform::Zone);
            let heard = Arc::new(Mutex::new(Vec::<String>::new()));
            let h = heard.clone();
            ls.set_gmsay_handler(Arc::new(move |_, _, m| h.lock().unwrap().push(m.into())));
            let (q, dir) = quests(&[(
                "testzone/Orc_Pawn.lua",
                "function event_say(e) error('only here') end",
            )]);
            npc_event(
                &q,
                Event::Say,
                vec![npc(10, "Orc_Pawn", 42), client(20)],
                "x",
            );
            drop(q);
            let _ = std::fs::remove_dir_all(dir);
            heard.lock().unwrap().clone()
        })
        .join()
        .unwrap();
        assert!(heard.iter().any(|m| m.contains("only here")), "{heard:?}");
    }

    #[test]
    fn lua_errors_do_not_stop_later_events() {
        let (q, dir) = quests(&[
            (
                "testzone/Orc_Pawn.lua",
                "function event_say(e) e.self:Say('before'); error('nope') end\nfunction event_spawn(e) e.self:Say('spawned') end",
            ),
            ("testzone/Broken.lua", "this is not lua"),
        ]);
        let r = npc_event(
            &q,
            Event::Say,
            vec![npc(10, "Orc_Pawn", 42), client(20)],
            "x",
        );
        assert_eq!(r.ret, 0);
        let r = npc_event(&q, Event::Spawn, vec![npc(10, "Orc_Pawn", 42)], "");
        assert_eq!(r.actions, vec![Action::Say(10, "spawned".into())]);
        let r = npc_event(&q, Event::Spawn, vec![npc(10, "Broken", 44)], "");
        assert_eq!(r.ret, 0);
        let r = npc_event(&q, Event::Spawn, vec![npc(10, "Orc_Pawn", 42)], "");
        assert_eq!(r.actions.len(), 1, "still alive");
        // the error is on the console with the default log settings (QuestInterface::AddError, quest_interface.h:373). The capture
        // is the process's: a fuzz test that sets its own meanwhile costs a try
        let shown = (0..5).any(|_| {
            let sink = Arc::new(Mutex::new(Vec::<String>::new()));
            let before = eq_log::instance().capture_console(Some(sink.clone()));
            npc_event(
                &q,
                Event::Say,
                vec![npc(10, "Orc_Pawn", 42), client(20)],
                "x",
            );
            eq_log::instance().capture_console(before);
            let lines = sink.lock().unwrap();
            lines
                .iter()
                .any(|l| l.contains("QuestError") && l.contains("nope"))
        });
        assert!(shown, "the script's error is on the console");
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn timers_fire_from_the_tick_and_stop_with_the_mob() {
        let (q, dir) = quests(&[(
            "testzone/Orc_Pawn.lua",
            "function event_spawn(e) eq.set_timer('t', 100) end\nfunction event_timer(e) e.self:Say('tick ' .. e.timer) end",
        )]);
        assert!(!q.has_timers.load(Ordering::Relaxed));
        npc_event(&q, Event::Spawn, vec![npc(10, "Orc_Pawn", 42)], "");
        assert!(q.has_timers.load(Ordering::Relaxed));
        let tick = |q: &Quests| {
            q.call(|reply| Req::Timers {
                snap: [npc(10, "Orc_Pawn", 42)].into_iter().collect(),
                reply,
            })
        };
        assert!(tick(&q).actions.is_empty(), "not due yet");
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(tick(&q).actions, vec![Action::Say(10, "tick t".into())]);
        // the mob leaves: its timers go
        q.tx.lock().unwrap().send(Req::StopTimers(10)).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert!(tick(&q).actions.is_empty());
        assert!(!q.has_timers.load(Ordering::Relaxed));
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hot_reload_swaps_scripts_and_keeps_the_timers() {
        let (q, dir) = quests(&[(
            "testzone/Orc_Pawn.lua",
            "function event_spawn(e) eq.set_timer('t', 100) end
function event_say(e) e.self:Say('old') end
function event_timer(e) e.self:Say('tick ' .. e.timer) end",
        )]);
        let tick = |q: &Quests| {
            q.call(|reply| Req::Timers {
                snap: [npc(10, "Orc_Pawn", 42)].into_iter().collect(),
                reply,
            })
        };
        let say = |q: &Quests| {
            npc_event(
                q,
                Event::Say,
                vec![npc(10, "Orc_Pawn", 42), client(20)],
                "x",
            )
        };
        npc_event(&q, Event::Spawn, vec![npc(10, "Orc_Pawn", 42)], "");
        assert_eq!(say(&q).actions, vec![Action::Say(10, "old".into())]);
        let f = dir.join("testzone/Orc_Pawn.lua");
        std::fs::write(
            &f,
            "function event_say(e) e.self:Say('new') end
function event_timer(e) e.self:Say('tock ' .. e.timer) end",
        )
        .unwrap();
        assert!(q.reload_file(f.clone()).is_empty());
        assert_eq!(say(&q).actions, vec![Action::Say(10, "new".into())]);
        // the timer set by the old script fires into the new one
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(tick(&q).actions, vec![Action::Say(10, "tock t".into())]);
        // a whole-engine reload keeps timers too, `reset` drops them
        std::fs::write(&f, "function event_say(e) e.self:Say('again') end").unwrap();
        assert!(q.reload(false).is_empty());
        assert_eq!(say(&q).actions, vec![Action::Say(10, "again".into())]);
        assert!(q.has_timers.load(Ordering::Relaxed));
        q.reload(true);
        assert!(!q.has_timers.load(Ordering::Relaxed));
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_watcher_reloads_a_changed_script() {
        let (q, dir) = quests(&[(
            "testzone/Orc_Pawn.lua",
            "function event_say(e) e.self:Say('old') end",
        )]);
        let say = |q: &Quests| {
            npc_event(
                q,
                Event::Say,
                vec![npc(10, "Orc_Pawn", 42), client(20)],
                "x",
            )
        };
        assert_eq!(say(&q).actions, vec![Action::Say(10, "old".into())]);
        q.set_watch(true);
        std::thread::sleep(Duration::from_millis(1200)); // first poll records the mtime
        let f = dir.join("testzone/Orc_Pawn.lua");
        std::fs::write(&f, "function event_say(e) e.self:Say('new') end").unwrap();
        let t = std::fs::File::options().write(true).open(&f).unwrap();
        t.set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(say(&q).actions, vec![Action::Say(10, "new".into())]);
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn handlers_are_timed_into_the_metrics_and_errors_counted() {
        let m = crate::metrics::ZoneMetrics::new();
        let (q, dir) = quests_with(
            &[(
                "testzone/Orc_Pawn.lua",
                "function event_say(e) end
function event_trade(e) error('boom') end",
            )],
            Some(m.clone()),
        );
        let snap = || vec![npc(10, "Orc_Pawn", 42), client(20)];
        npc_event(&q, Event::Say, snap(), "hail");
        npc_event(&q, Event::Trade, snap(), "");
        let t = m.registry.render();
        assert!(
            t.contains(
                "zone_lua_event_seconds_count{event=\"event_say\"} 1
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "zone_lua_event_seconds_count{event=\"event_trade\"} 1
"
            ),
            "{t}"
        );
        assert!(t.contains("zone_lua_errors_total{script=\"npc_"), "{t}");
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn death_event_fields_and_player_scripts() {
        let (q, dir) = quests(&[
            (
                "testzone/Orc_Pawn.lua",
                "function event_death_complete(e) e.self:Say(e.killer_id .. ' ' .. e.damage .. ' ' .. e.skill_id .. ' ' .. e.killed_entity_id .. ' ' .. e.corpse:GetID()) end",
            ),
            (
                "testzone/player.lua",
                "function event_enter_zone(e) e.self:Message(1, 'hello ' .. e.self:GetName()) end",
            ),
        ]);
        let r = q.call(|reply| Req::Npc {
            event: Event::DeathComplete,
            npc: 10,
            init: Some(EntRef::client(20)),
            data: "20 33 0 28 10 0 0 0 0".into(),
            extra_data: 0,
            extra: vec![EntRef::corpse(10), EntRef::npc(10)],
            trade: None,
            snap: [npc(10, "Orc_Pawn", 42), client(20)].into_iter().collect(),
            reply,
        });
        assert_eq!(r.actions, vec![Action::Say(10, "20 33 28 10 10".into())]);
        let r = q.call(|reply| Req::Player {
            event: Event::EnterZone,
            client: 20,
            data: String::new(),
            extra_data: 0,
            item: None,
            other: None,
            extra_items: vec![],
            snap: [client(20)].into_iter().collect(),
            reply,
        });
        assert_eq!(
            r.actions,
            vec![Action::Message(20, 1, "hello Tester".into())]
        );
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A `HostAction::Custom` a script's Lua extension queued reaches `ZoneHooks::quest_custom_action`,
    /// and `ZoneHooks::lua_extension` is what `quests_start` hands the engine.
    #[tokio::test]
    async fn custom_actions_reach_the_hook() {
        use crate::hooks::{Fut, ZoneHooks};
        #[derive(Default)]
        struct H(Mutex<Vec<String>>);
        impl ZoneHooks for H {
            fn quest_custom_action<'a>(
                &'a self,
                _z: &'a mut Server,
                name: &'a str,
                id: u32,
                args: &'a [String],
            ) -> Fut<'a, ()> {
                self.0.lock().unwrap().push(format!("{name} {id} {args:?}"));
                Box::pin(async {})
            }
        }
        let h = Arc::new(H::default());
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.hooks = h.clone();
        s.quest_pending.push(Action::Do(HostAction::Custom {
            name: "mark".into(),
            id: 9,
            args: vec!["a".into()],
        }));
        s.quest_flush().await;
        assert_eq!(*h.0.lock().unwrap(), vec!["mark 9 [\"a\"]".to_string()]);
        assert!(crate::hooks::Vanilla.lua_extension().is_none());
    }

    /// `rust-server`: a zone thread's script thread sends its lines to that zone's websocket subscribers.
    #[test]
    fn a_script_error_reaches_its_zones_websocket_subscribers() {
        use eq_log::Category::Quests;
        let ls = eq_log::instance();
        let before = ls.settings_of(Quests);
        let mut shown = before;
        (shown.log_to_console, shown.is_category_enabled) = (1, 1);
        ls.set_settings_of(Quests, shown);
        let (s, _rx) = crate::itest::server(0, crate::db::Db::none(), vec![]);
        s.follow_log();
        let mut lines = crate::api_service::zone_log_events().unwrap().subscribe();
        let (q, dir) = quests(&[(
            "testzone/Orc_Pawn.lua",
            "function event_say(e) error('only here') end",
        )]);
        npc_event(
            &q,
            Event::Say,
            vec![npc(10, "Orc_Pawn", 42), client(20)],
            "x",
        );
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
        eq_log::instance().set_settings_of(Quests, before);
        let heard: Vec<String> = std::iter::from_fn(|| lines.try_recv().ok())
            .map(|(_, frame)| frame)
            .collect();
        assert!(heard.iter().any(|l| l.contains("only here")), "{heard:?}");
    }
}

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
