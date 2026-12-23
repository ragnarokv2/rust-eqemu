//! The hate list reads of `Lua_Mob`: `CheckAggro`, `GetHateAmount`, the counts, the filtered and shuffled lists
//! and the random and closest picks work on the snapshot of the NPC's list (`MobInfo::hate_list` and
//! `hate_entries`, both in the order added, as `GetHateList` answers upstream); the most hated is asked of the zone.

use mlua::{AnyUserData, UserDataMethods};

use crate::api::{info, iterable, kind_of, mk, null};
use crate::bindings::Ent;
use crate::host::{EntKind, EntRef, HateFilter, MobQuery, STATE_DIVINE_AURA, STATE_MEZZED};

/// The entries of the list in order, the kind filter applied. A bot is no NPC here: `Bot::IsNPC` is false upstream
/// (bot.h:326), so the NPC filter leaves bots out and `entries_bots` picks them.
fn entries(e: &Ent, kind: Option<EntKind>) -> Vec<(u32, i64, i64)> {
    info(e)
        .map(|i| i.hate_entries.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _, _)| is_kind(e, *id, kind))
        .collect()
}

fn is_kind(e: &Ent, id: u32, kind: Option<EntKind>) -> bool {
    kind.is_none_or(|k| {
        e.host
            .mob(id)
            .is_some_and(|m| m.kind == Some(k) && (k != EntKind::Npc || m.bot_id == 0))
    })
}

/// The ids of the list in order, the kind filter applied: what a random or closest pick chooses from
fn ids(e: &Ent, kind: Option<EntKind>) -> Vec<u32> {
    info(e)
        .map(|i| i.hate_list.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|&id| is_kind(e, id, kind))
        .collect()
}

fn bot_ids(e: &Ent) -> Vec<u32> {
    entries_bots(e, 0).into_iter().map(|x| x.0).collect()
}

/// The bots of the list (`HateList::GetFilteredHateList(EntityFilterType::Bots[, distance])`): the distance is
/// measured without z from the list's owner
fn entries_bots(e: &Ent, distance: u32) -> Vec<(u32, i64, i64)> {
    let me = info(e).map(|i| i.pos);
    info(e)
        .map(|i| i.hate_entries.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _, _)| {
            let Some(m) = e.host.mob(*id).filter(|m| m.bot_id != 0) else {
                return false;
            };
            distance == 0
                || me.is_some_and(|me| {
                    let d = f64::from(distance);
                    f64::from((m.pos[0] - me[0]).powi(2) + (m.pos[1] - me[1]).powi(2)) <= d * d
                })
        })
        .collect()
}

/// `{ entries = {{ent =, damage =, hate =, frenzy =}, ...} }` as `GetHateList` answers
fn list_table(lua: &mlua::Lua, e: &Ent, v: Vec<(u32, i64, i64)>) -> mlua::Result<mlua::Table> {
    let t = lua.create_table()?;
    let list = lua.create_table()?;
    for (k, (id, damage, hate)) in v.into_iter().enumerate() {
        let h = lua.create_table()?;
        h.set("ent", mk(lua, &e.host, kind_of(&e.host, id))?)?;
        h.set("damage", damage)?;
        h.set("hate", hate)?;
        h.set("frenzy", false)?;
        list.set(k + 1, h)?;
    }
    iterable(lua, &list)?;
    t.set("entries", list)?;
    Ok(t)
}

fn target(o: Option<AnyUserData>) -> EntRef {
    o.and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
        .unwrap_or_else(null)
}

/// `HateList::GetMobWithMostHateOnList` of the live list, 0 for nobody. An empty list in the snapshot is also the
/// wiped one the death events show.
fn most_hate(e: &Ent, filter: HateFilter) -> u32 {
    if info(e).is_none_or(|i| i.hate_list.is_empty()) {
        return 0;
    }
    u32::try_from(e.host.mob_query(e.r.id, MobQuery::HateTop(filter))).unwrap_or(0)
}

fn picked(lua: &mlua::Lua, e: &Ent, id: u32) -> mlua::Result<AnyUserData> {
    let r = if id == 0 {
        null()
    } else {
        kind_of(&e.host, id)
    };
    mk(lua, &e.host, r)
}

/// `HateList::GetRandomMobOnHateList`: one of the entries, by Lua's `math.random` (as `ChooseRandom`)
fn random(lua: &mlua::Lua, e: &Ent, v: Vec<u32>) -> mlua::Result<AnyUserData> {
    if v.is_empty() {
        return picked(lua, e, 0);
    }
    let random: mlua::Function = lua.globals().get::<mlua::Table>("math")?.get("random")?;
    let k: usize = random.call(v.len())?;
    picked(lua, e, v[k.clamp(1, v.len()) - 1])
}

/// `HateList::GetClosestEntOnHateList` (hate_list.cpp:153-205): the nearest of the entries in x and y (a tie goes to
/// the later one), its squared distance no more than `close_distance` 99999.9; with the nearest under divine aura,
/// or nobody that near, the most hated of the whole list, of whatever kind.
fn closest(lua: &mlua::Lua, e: &Ent, v: Vec<u32>, skip_mezzed: bool) -> mlua::Result<AnyUserData> {
    let Some(me) = info(e) else {
        return picked(lua, e, 0);
    };
    let mut best: Option<(u32, f32, u32)> = None;
    for id in v {
        let Some(i) = e.host.mob(id) else { continue };
        if skip_mezzed && i.state & STATE_MEZZED != 0 {
            continue;
        }
        let d = (i.pos[0] - me.pos[0]).powi(2) + (i.pos[1] - me.pos[1]).powi(2);
        if d <= best.map_or(99_999.9, |b| b.1) {
            best = Some((id, d, i.state));
        }
    }
    match best {
        Some((id, _, state)) if state & STATE_DIVINE_AURA == 0 => picked(lua, e, id),
        _ => picked(lua, e, most_hate(e, HateFilter::All)),
    }
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    m.add_method("CheckAggro", |_, e, o: Option<AnyUserData>| {
        let t = target(o);
        Ok(e.r.kind == EntKind::Npc
            && t.kind != EntKind::Null
            && info(e).is_some_and(|i| i.hate_list.contains(&t.id)))
    });
    // GetHateAmount(other[, is_damage]): HateList::GetEntHateAmount, the damage of the entry for `true`
    m.add_method(
        "GetHateAmount",
        |_, e, (o, is_damage): (Option<AnyUserData>, Option<bool>)| {
            let t = target(o);
            Ok(entries(e, None)
                .into_iter()
                .find(|(id, _, _)| *id == t.id && t.kind != EntKind::Null)
                .map_or(0, |(_, damage, hate)| {
                    if is_damage.unwrap_or(false) {
                        damage
                    } else {
                        hate
                    }
                }))
        },
    );
    // GetDamageAmount(other): HateList::GetEntHateAmount(other, true)
    m.add_method("GetDamageAmount", |_, e, o: Option<AnyUserData>| {
        let t = target(o);
        Ok(entries(e, None)
            .into_iter()
            .find(|(id, _, _)| *id == t.id && t.kind != EntKind::Null)
            .map_or(0, |(_, damage, _)| damage))
    });
    for (name, kind) in [
        ("GetHateListClientCount", EntKind::Client),
        ("GetHateListNPCCount", EntKind::Npc),
    ] {
        m.add_method(
            name,
            move |_, e, ()| Ok(entries(e, Some(kind)).len() as u32),
        );
    }
    for (name, kind) in [
        ("GetHateListClients", Some(EntKind::Client)),
        ("GetHateListNPCs", Some(EntKind::Npc)),
        // GetFilteredHateList() with no filter: the whole list
        ("GetHateListByDistance", None),
    ] {
        m.add_method(name, move |lua, e, ()| list_table(lua, e, entries(e, kind)));
    }
    // the bot twins of the lists and picks above (lua_mob.cpp: GetHateListBotCount, GetHateListBots([distance]),
    // GetHateTopBot, GetHateRandomBot, GetHateClosestBot([skip_mezzed]))
    m.add_method("GetHateListBotCount", |_, e, ()| {
        Ok(entries_bots(e, 0).len() as u32)
    });
    m.add_method("GetHateListBots", |lua, e, distance: Option<u32>| {
        list_table(lua, e, entries_bots(e, distance.unwrap_or(0)))
    });
    // lua_mob.cpp:2469 drops GetHateClosestBot's skip_mezzed
    m.add_method("GetHateClosestBot", |lua, e, _skip_mezzed: Option<bool>| {
        closest(lua, e, bot_ids(e), false)
    });
    m.add_method("GetHateRandomBot", |lua, e, ()| random(lua, e, bot_ids(e)));
    // GetCloseMobList([distance[, ignore_self]]): a mob list like EntityList's
    m.add_method(
        "GetCloseMobList",
        |lua, e, (d, ignore): (Option<f32>, Option<bool>)| {
            let v =
                crate::entity_list_api::close_mobs(&*e.host, e.r.id, d, ignore.unwrap_or(false));
            crate::api::EntityList {
                host: e.host.clone(),
                inner: None,
            }
            .list(lua, v)
        },
    );
    m.add_method("GetShuffledHateList", |lua, e, ()| {
        let mut v = entries(e, None);
        // Fisher-Yates over a xorshift seeded by the clock
        let mut s = e.host.now_ms() | 1;
        for i in (1..v.len()).rev() {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            v.swap(i, (s % (i as u64 + 1)) as usize);
        }
        list_table(lua, e, v)
    });
    for (name, filter) in [
        ("GetHateTop", HateFilter::All),
        ("GetHateTopBot", HateFilter::Bots),
        ("GetHateTopClient", HateFilter::Clients),
        ("GetHateTopNPC", HateFilter::Npcs),
    ] {
        m.add_method(name, move |lua, e, ()| picked(lua, e, most_hate(e, filter)));
    }
    for (name, kind) in [
        ("GetHateRandom", None),
        ("GetHateRandomClient", Some(EntKind::Client)),
        ("GetHateRandomNPC", Some(EntKind::Npc)),
    ] {
        m.add_method(name, move |lua, e, ()| random(lua, e, ids(e, kind)));
    }
    for (name, kind) in [
        ("GetHateClosest", None),
        ("GetHateClosestClient", Some(EntKind::Client)),
        ("GetHateClosestNPC", Some(EntKind::Npc)),
    ] {
        m.add_method(name, move |lua, e, skip_mezzed: Option<bool>| {
            closest(lua, e, ids(e, kind), skip_mezzed.unwrap_or(false))
        });
    }
}
