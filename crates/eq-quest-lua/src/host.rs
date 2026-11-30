//! The zone side of the quest engine. The engine never touches entities itself: every Mob/Client/NPC
//! method a script calls lands here, keyed by entity id. A real zone implements this later; tests use
//! a fake. Methods take `&self` (the engine holds the host in an `Rc` and Lua callbacks re-enter it),
//! so an implementation uses interior mutability.

/// What kind of entity a script object wraps (C++: the Lua_Mob / Lua_Client / Lua_NPC / Lua_Corpse class).
/// `Null` is the C++ "Lua_Mob with a null pointer": every method returns its default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntKind {
    Npc,
    Client,
    Corpse,
    Null,
}

/// An entity handed to a script (`e.self`, `e.other`, ...), by entity id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntRef {
    pub id: u32,
    pub kind: EntKind,
}

impl EntRef {
    pub fn npc(id: u32) -> Self {
        Self {
            id,
            kind: EntKind::Npc,
        }
    }
    pub fn client(id: u32) -> Self {
        Self {
            id,
            kind: EntKind::Client,
        }
    }
    pub fn corpse(id: u32) -> Self {
        Self {
            id,
            kind: EntKind::Corpse,
        }
    }
}

/// Arguments of `Client:SummonItem(item_id, charges, aug1 .. aug5)`; C++ defaults: charges -1, augs 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SummonItem {
    pub item_id: u32,
    pub charges: i16,
    pub augments: [u32; 5],
}

pub trait QuestHost {
    /// `zone->GetShortName()`.
    fn zone_short_name(&self) -> String;
    /// `zone->GetInstanceVersion()`.
    fn instance_version(&self) -> u32;
    /// `zone->IsLoaded()` (player scripts are only looked up once the zone is loaded).
    fn zone_loaded(&self) -> bool;
    /// `content_db.LoadNPCTypesData(id)->name`; `None` when the npc_types row does not exist.
    fn npc_type_name(&self, npc_type_id: u32) -> Option<String>;
    /// `npc->GetNPCTypeID()` for a spawned NPC entity (0 for anything else).
    fn npc_type_id(&self, entity_id: u32) -> u32;
    /// Monotonic milliseconds; quest timers (`eq.set_timer`) are measured against it.
    fn now_ms(&self) -> u64;
    /// `IsValidSpell(id)`.
    fn is_valid_spell(&self, spell_id: u32) -> bool;

    fn mob_name(&self, id: u32) -> String;
    fn mob_hp(&self, id: u32) -> i64;
    fn mob_level(&self, id: u32) -> i32;
    /// `Mob:Say(msg[, language])`.
    fn mob_say(&self, id: u32, msg: &str, language: Option<u8>);
    /// `Mob:Shout(msg[, language])`.
    fn mob_shout(&self, id: u32, msg: &str, language: Option<u8>);
    fn mob_emote(&self, id: u32, msg: &str);
    /// `Mob:Message(type, msg)` (a client gets a chat line of that color/type).
    fn mob_message(&self, id: u32, msg_type: u32, msg: &str);
    /// `Client:AddEXP(exp)` (ExpSource::Quest).
    fn client_add_exp(&self, id: u32, exp: u32);
    fn client_summon_item(&self, id: u32, item: &SummonItem);

    /// Where script errors go (C++ `LogQuests` + `LogQuestErrors`). Default: stderr.
    fn log_quest_error(&self, msg: &str) {
        eprintln!("[quests] {}", msg.trim());
    }
}
