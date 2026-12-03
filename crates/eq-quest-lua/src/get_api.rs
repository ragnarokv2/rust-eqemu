//! The table-driven Lua_Mob / Lua_NPC / Lua_Client methods that read one live value of the zone
//! (`QuestHost::mob_get`, keyed by the Lua name) or change one (`MobOp::Set`). One row per method:
//! the zone answers with a number, the row says how the script sees it.

use mlua::{UserDataMethods, Value, Variadic};

use crate::bindings::Ent;
use crate::host::{EntKind, HostAction, MobOp};

/// Which script class has the method (a call on another kind is the Lua "nil value" error).
#[derive(Clone, Copy, PartialEq)]
enum Who {
    Mob,
    Npc,
    Client,
}

#[derive(Clone, Copy)]
enum Ty {
    Int,
    Float,
    Bool,
    /// an entity id: the script gets the mob (a null one for 0)
    Ent,
}
use Ty::*;
use Who::*;

/// (Lua name, class, how the script sees the answer)
const GETTERS: &[(&str, Who, Ty)] = &[
    ("GetNPCFactionID", Npc, Int),
    ("IsMultiQuestEnabled", Npc, Bool),
    // ---- NPC state the zone keeps ----
    ("GetAccuracyRating", Npc, Int),
    ("GetAvoidanceRating", Npc, Int),
    ("GetRawAC", Npc, Int),
    ("GetAttackDelay", Npc, Int),
    ("GetAttackSpeed", Npc, Float),
    ("GetSlowMitigation", Mob, Float),
    ("GetFollowDistance", Mob, Int),
    ("GetFollowCanRun", Mob, Bool),
    ("GetKeepsSoldItems", Mob, Bool),
    ("GetNPCAggro", Npc, Bool),
    ("GetNPCSpellsID", Npc, Int),
    ("GetNPCSpellsEffectsID", Npc, Int),
    ("GetNPCTintIndex", Npc, Int),
    ("GetPrimSkill", Npc, Int),
    ("GetSecSkill", Npc, Int),
    ("IsAnimal", Npc, Bool),
    ("IsGuarding", Npc, Bool),
    ("IsRaidTarget", Mob, Bool),
    ("IsRareSpawn", Mob, Bool),
    ("IsUnderwaterOnly", Mob, Bool),
    ("GetMaxWp", Npc, Int),
    ("GetWaypointMax", Npc, Int),
    ("GetMaxDamage", Npc, Int),
    ("GetNPCHate", Npc, Int),
    ("GetSwarmOwner", Npc, Ent),
    ("GetSwarmTarget", Npc, Ent),
    ("IsLDoNTrapped", Npc, Bool),
    ("GetLDoNTrapType", Npc, Int),
    ("GetLDoNTrapSpellID", Npc, Int),
    ("IsLDoNLocked", Npc, Bool),
    ("GetLDoNLockedSkill", Npc, Int),
    ("IsLDoNTrapDetected", Npc, Bool),
    // ---- Client state the profile keeps ----
    ("GetAnon", Client, Int),
    ("GetAFK", Client, Int),
    ("GetBaseFace", Client, Int),
    ("GetFace", Client, Int),
    ("GetBaseSTR", Client, Int),
    ("GetBaseSTA", Client, Int),
    ("GetBaseCHA", Client, Int),
    ("GetBaseDEX", Client, Int),
    ("GetBaseINT", Client, Int),
    ("GetBaseAGI", Client, Int),
    ("GetBaseWIS", Client, Int),
    ("GetEXP", Client, Int),
    ("GetPVPPoints", Client, Int),
    ("GetRadiantCrystals", Client, Int),
    ("GetEbonCrystals", Client, Int),
    ("GetRaidPoints", Client, Int),
    ("GetGroupPoints", Client, Int),
    ("GetTotalSecondsPlayed", Client, Int),
    ("GetHorseId", Client, Int),
    ("GetAAPoints", Client, Int),
    ("GetHunger", Client, Int),
    ("GetThirst", Client, Int),
    ("GetIntoxication", Client, Int),
];

/// (Lua name, class): `MobOp::Set { key: name, args }` with the numeric arguments of the call
const SETTERS: &[(&str, Who)] = &[
    ("MultiQuestEnable", Npc),
    ("SetFollowDistance", Mob),
    ("SetFollowCanRun", Mob),
    ("SetKeepsSoldItems", Mob),
    ("SetPrimSkill", Npc),
    ("SetSecSkill", Npc),
    ("SetNPCTintIndex", Npc),
    ("SetSaveWaypoint", Npc),
    ("SetCopper", Npc),
    ("SetSilver", Npc),
    ("SetGold", Npc),
    ("SetPlatinum", Npc),
    ("AddCash", Npc),
    ("SetLDoNTrapped", Npc),
    ("SetLDoNTrapType", Npc),
    ("SetLDoNTrapSpellID", Npc),
    ("SetLDoNLocked", Npc),
    ("SetLDoNLockedSkill", Npc),
    ("SetLDoNTrapDetected", Npc),
];

fn allowed(e: &Ent, who: Who, name: &str) -> mlua::Result<bool> {
    let ok = match (who, e.r.kind) {
        (_, EntKind::Null) => return Ok(false),
        (Mob, _) => true,
        (Npc, EntKind::Npc) | (Client, EntKind::Client) => true,
        _ => false,
    };
    if ok {
        Ok(true)
    } else {
        Err(mlua::Error::runtime(format!(
            "attempt to call method '{name}' (a nil value)"
        )))
    }
}

/// The numbers of a call: numbers as they are, a flag as 0 / 1, an entity as its id.
fn nums(args: &Variadic<Value>) -> [f64; 4] {
    let mut out = [0.0; 4];
    for (o, a) in out.iter_mut().zip(args.iter()) {
        *o = match a {
            Value::Integer(i) => *i as f64,
            Value::Number(n) => *n,
            Value::Boolean(b) => f64::from(u8::from(*b)),
            Value::UserData(u) => u.borrow::<Ent>().map_or(0.0, |e| f64::from(e.r.id)),
            _ => 0.0,
        };
    }
    out
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    for &(name, who, ty) in GETTERS {
        m.add_method(name, move |lua, e, args: Variadic<Value>| {
            let a = nums(&args);
            let v = if allowed(e, who, name)? {
                e.host.mob_get(e.r.id, name, [a[0], a[1]]).unwrap_or(0.0)
            } else {
                0.0
            };
            Ok(match ty {
                Int => Value::Integer(v as i64),
                Float => Value::Number(v),
                Bool => Value::Boolean(v != 0.0),
                Ent => Value::UserData(crate::api::mk(
                    lua,
                    &e.host,
                    crate::api::kind_of(&e.host, v as u32),
                )?),
            })
        });
    }
    for &(name, who) in SETTERS {
        m.add_method(name, move |_, e, args: Variadic<Value>| {
            if allowed(e, who, name)? {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::Set {
                        key: name,
                        args: nums(&args),
                    },
                });
            }
            Ok(())
        });
    }
}
