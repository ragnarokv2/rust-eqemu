//! `Lua_EntityList` methods built from the host's entity reads: the lookups by account or name, the random
//! picks, the shuffled client list, the NPC lists by type id, the signals, the status message and the two
//! name helpers; and the calls that change the zone (`HostAction::ListOp`).

use mlua::{AnyUserData, UserDataMethods, Value};

use crate::api::{EntityList, mk, null};
use crate::bindings::Ent;
use crate::host::{EntKind, EntRef, HostAction, ListOp};

/// A script's `{1, 2, 3}` list of ids: values up to the first nil, as the C++ walks it.
fn ids(t: &Value) -> Option<Vec<u32>> {
    let Value::Table(t) = t else { return None };
    let mut out = vec![];
    for i in 1.. {
        match t.get::<Value>(i) {
            Ok(Value::Integer(n)) => out.push(n as u32),
            Ok(Value::Number(n)) => out.push(n as u32),
            _ => break,
        }
    }
    Some(out)
}

/// `EntityList::RemoveNumbers`: the name without its digits, 63 bytes at most.
fn remove_numbers(name: &str) -> String {
    name.bytes()
        .take(64)
        .filter(|c| !c.is_ascii_digit())
        .take(63)
        .map(char::from)
        .collect()
}

/// `Seperator::IsNumber`
fn is_number(s: &str) -> bool {
    let mut seen_dec = false;
    if s.is_empty() {
        return false;
    }
    for (i, c) in s.bytes().enumerate() {
        if !c.is_ascii_digit() {
            if c == b'.' && !seen_dec {
                seen_dec = true;
            } else if i == 0 && (c == b'-' || c == b'+') && s.len() > 1 {
            } else {
                return false;
            }
        }
    }
    true
}

/// `EntityList::MakeNameUnique`: the name and the first free 3-digit suffix among the names that start with
/// it. Fixed vs C++: a suffix outside 0 to 299 is ignored (the C++ indexes `used[300]` with it).
fn make_name_unique(name: &str, names: &[String]) -> String {
    let mut name: String = name.chars().take(61).collect();
    loop {
        let mut used = [false; 300];
        let len = name.len();
        for n in names {
            if n.len() >= len
                && n.is_char_boundary(len)
                && n[..len].eq_ignore_ascii_case(&name)
                && is_number(&n[len..])
                && let Ok(v) = n[len..].trim_start_matches('+').parse::<f64>()
                && (0.0..300.0).contains(&v)
            {
                used[v as usize] = true;
            }
        }
        if let Some(i) = used.iter().position(|u| !u) {
            return format!("{name}{i:03}");
        }
        // every suffix is taken: the C++ puts a '!' in front and tries again
        name = format!("!{name}").chars().take(61).collect();
    }
}

/// `GetRandomMob / GetRandomNPC` arguments: x, y, z, distance and the mob to leave out
type RandomArgs = (
    Option<f32>,
    Option<f32>,
    Option<f32>,
    Option<f32>,
    Option<AnyUserData>,
);

pub(crate) fn add_methods<M: UserDataMethods<EntityList>>(m: &mut M) {
    use crate::act_api::{ActOp, AreaSpellRest, area_op, area_spell_op};
    type AreaAttackArgs = (
        Option<AnyUserData>,
        f32,
        Option<i32>,
        Option<i32>,
        Option<bool>,
        Option<i32>,
    );
    let mob = |o: Option<AnyUserData>| {
        o.and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
            .unwrap_or_else(null)
    };
    // ClearFeignAggro(who) / OpenDoorsNear(opener): the mob's own op, a null or wrong kind does nothing
    for (name, kind) in [
        ("ClearFeignAggro", EntKind::Client),
        ("OpenDoorsNear", EntKind::Npc),
    ] {
        m.add_method(name, move |_, l, who: Option<AnyUserData>| {
            let w = mob(who);
            // Mob::ClearFeignAggro of EntityList takes any mob; only a player can feign
            if w.kind != EntKind::Null && (w.kind == kind || name == "ClearFeignAggro") {
                l.host.act(HostAction::MobOp {
                    id: w.id,
                    op: crate::MobOp::Set {
                        key: name,
                        args: [0.0; 4],
                    },
                });
            }
            Ok(())
        });
    }
    // Message(guild_id, type, message): every client (of that guild when the id is not 0) gets the line
    m.add_method("Message", |_, l, (guild, typ, msg): (u32, u32, String)| {
        for c in l.host.entities(EntKind::Client) {
            if guild == 0 || l.host.mob(c.id).is_some_and(|i| i.guild_id == guild) {
                l.host.mob_message(c.id, typ, &msg);
            }
        }
        Ok(())
    });
    // Marquee(type, message): EntityList::Marquee with the default duration of 3000 ms
    m.add_method("Marquee", |_, l, (typ, text): (u32, String)| {
        for c in l.host.entities(EntKind::Client) {
            l.host.act(HostAction::Marquee {
                client: c.id,
                typ,
                priority: 510,
                fade_in: 0,
                fade_out: 3000,
                duration: 3000,
                text: text.clone(),
            });
        }
        Ok(())
    });
    // AreaAttack(attacker, distance[, slot[, count[, is_from_spell[, rounds]]]])
    m.add_method(
        "AreaAttack",
        move |_, l, (a, distance, slot, count, from_spell, rounds): AreaAttackArgs| {
            area_op(
                &l.host,
                mob(a),
                ActOp::AreaAttack {
                    distance,
                    slot: slot.unwrap_or(13),
                    count: count.unwrap_or(0),
                    from_spell: from_spell.unwrap_or(false),
                    rounds: rounds.unwrap_or(1),
                },
            );
            Ok(())
        },
    );
    // AreaSpell(caster, center, spell[, affect_caster[, resist_adjust[, max_targets]]])
    m.add_method(
        "AreaSpell",
        move |_,
              l,
              (c, center, spell, rest): (
            Option<AnyUserData>,
            Option<AnyUserData>,
            u32,
            AreaSpellRest,
        )| {
            let center = mob(center);
            if center.kind != EntKind::Null {
                area_op(&l.host, mob(c), area_spell_op(center, spell, rest));
            }
            Ok(())
        },
    );
    // MassGroupBuff(caster, center, spell[, affect_caster])
    m.add_method(
        "MassGroupBuff",
        move |_,
              l,
              (c, center, spell, affect): (
            Option<AnyUserData>,
            Option<AnyUserData>,
            u32,
            Option<bool>,
        )| {
            let center = mob(center);
            if center.kind != EntKind::Null {
                area_op(
                    &l.host,
                    mob(c),
                    ActOp::MassGroupBuff {
                        center: center.id,
                        spell,
                        affect_caster: affect.unwrap_or(true),
                    },
                );
            }
            Ok(())
        },
    );
    // AreaTaunt(client[, range[, bonus_hate]])
    m.add_method(
        "AreaTaunt",
        move |_, l, (c, range, bonus): (Option<AnyUserData>, Option<f32>, Option<i64>)| {
            let who = mob(c);
            if who.kind == EntKind::Client {
                area_op(
                    &l.host,
                    who,
                    ActOp::AreaTaunt {
                        range: range.unwrap_or(0.0),
                        bonus_hate: bonus.unwrap_or(0),
                    },
                );
            }
            Ok(())
        },
    );
    // GetCloseMobList(mob[, distance[, ignore_self]])
    m.add_method(
        "GetCloseMobList",
        |lua, l, (o, d, ignore): (AnyUserData, Option<f32>, Option<bool>)| {
            let me = o.borrow::<Ent>().map_or(0, |e| e.r.id);
            l.list(lua, close_mobs(&*l.host, me, d, ignore.unwrap_or(false)))
        },
    );
    // GetClientByWID(wid): EntityList::GetClientByWID
    m.add_method("GetClientByWID", |lua, l, wid: u32| {
        let r = l
            .host
            .entities(EntKind::Client)
            .into_iter()
            .find(|r| l.host.mob_get(r.id, "GetWID", [0.0; 2]) == Some(f64::from(wid)));
        mk(lua, &l.host, r.unwrap_or_else(null))
    });
    m.add_method("GetClientByAccID", |lua, l, acct: u32| {
        let r = l
            .host
            .entities(EntKind::Client)
            .into_iter()
            .find(|r| l.host.mob(r.id).is_some_and(|i| i.account_id == acct));
        mk(lua, &l.host, r.unwrap_or_else(null))
    });
    m.add_method("GetCorpseByName", |lua, l, name: String| {
        let r = l.host.entities(EntKind::Corpse).into_iter().find(|r| {
            l.host
                .mob(r.id)
                .is_some_and(|i| i.name.eq_ignore_ascii_case(&name))
        });
        mk(lua, &l.host, r.unwrap_or_else(null))
    });
    // GetRandomMob / GetRandomNPC / GetRandomClient([x, y, z, distance[, exclude]]): a spot at x = y = 0 means the
    // whole zone, `exclude` is left out
    for (name, npcs, clients) in [
        ("GetRandomMob", true, true),
        ("GetRandomNPC", true, false),
        ("GetRandomClient", false, true),
    ] {
        m.add_method(name, move |lua, l, a: RandomArgs| {
            let mut all = if npcs {
                // GetRandomNPC walks `npc_list`; GetRandomMob `mob_list`, which still holds a dying NPC
                if clients {
                    l.host.entities(EntKind::Npc)
                } else {
                    crate::api::npc_list(&l.host)
                }
            } else {
                Vec::new()
            };
            if clients {
                all.extend(l.host.entities(EntKind::Client));
                all.sort_by_key(|r| r.id);
            }
            let (x, y, z, d) = (
                a.0.unwrap_or(0.0),
                a.1.unwrap_or(0.0),
                a.2.unwrap_or(0.0),
                a.3.unwrap_or(0.0),
            );
            let exclude = a.4.and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r.id));
            let whole = x == 0.0 && y == 0.0;
            let near: Vec<EntRef> = all
                .into_iter()
                .filter(|r| Some(r.id) != exclude)
                .filter(|r| {
                    whole
                        || l.host.mob(r.id).is_some_and(|i| {
                            (i.pos[0] - x).powi(2) + (i.pos[1] - y).powi(2) + (i.pos[2] - z).powi(2)
                                <= d * d
                        })
                })
                .collect();
            // shortcut: the pick is by the clock, not the zone's random
            let pick = if near.is_empty() {
                null()
            } else {
                near[(l.host.now_ms() as usize) % near.len()]
            };
            mk(lua, &l.host, pick)
        });
    }
    m.add_method("GetShuffledClientList", |lua, l, ()| {
        let mut v = l.host.entities(EntKind::Client);
        // Fisher-Yates over a xorshift seeded by the clock
        let mut s = l.host.now_ms() | 1;
        for i in (1..v.len()).rev() {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            v.swap(i, (s % (i as u64 + 1)) as usize);
        }
        l.list(lua, v)
    });
    // upstream's two calls are swapped (kept): GetNPCsByIDs answers the NPCs whose type is NOT in the list,
    // GetNPCsByExcludedIDs the ones that are
    for (name, in_list) in [("GetNPCsByIDs", false), ("GetNPCsByExcludedIDs", true)] {
        m.add_method(name, move |lua, l, t: Value| {
            let Some(want) = ids(&t) else {
                return l.list(lua, vec![]);
            };
            let v = crate::api::npc_list(&l.host)
                .into_iter()
                .filter(|r| want.contains(&l.host.npc_type_id(r.id)) == in_list)
                .collect();
            l.list(lua, v)
        });
    }
    // GetDoorsByID(entity_id): the door with that entity id (a null door when there is none)
    m.add_method("GetDoorsByID", |lua, l, id: i32| {
        let found = u32::try_from(id).ok().and_then(|e| {
            l.host
                .door_ids()
                .into_iter()
                .find(|d| l.host.door_info(*d).is_some_and(|i| i.entity_id == e))
        });
        crate::data_api::door_object(lua, &l.host, found.unwrap_or(0))
    });
    // GetGroupByLeaderName(name): the group whose leader has that name (case sensitive, as strcmp)
    m.add_method("GetGroupByLeaderName", |lua, l, name: String| {
        let found = l
            .host
            .entities(EntKind::Client)
            .into_iter()
            .filter_map(|r| l.host.mob(r.id))
            .filter(|i| i.group_id != 0)
            .find(|i| {
                l.host
                    .mob_get_str(0, "Group:GetLeaderName", [f64::from(i.group_id), 0.0])
                    .is_some_and(|n| n == name)
            });
        lua.create_userdata(crate::api::Group {
            host: l.host.clone(),
            id: found.as_ref().map_or(0, |i| i.group_id),
            members: found.map_or(vec![], |i| i.group_members.clone()),
        })
    });
    m.add_method("GetDoorsByDBID", |lua, l, db_id: u32| {
        let found = l
            .host
            .door_ids()
            .into_iter()
            .find(|d| l.host.door_info(*d).is_some_and(|i| i.db_id == db_id));
        match found {
            Some(id) => crate::data_api::door_object(lua, &l.host, id),
            None => crate::data_api::door_object(lua, &l.host, 0),
        }
    });
    m.add_method("GetGroupByMob", |lua, l, c: Option<AnyUserData>| {
        let i = c
            .and_then(|c| c.borrow::<Ent>().ok().map(|c| c.r))
            .and_then(|r| l.host.mob(r.id))
            .filter(|i| i.group_id != 0);
        lua.create_userdata(crate::api::Group {
            host: l.host.clone(),
            id: i.as_ref().map_or(0, |i| i.group_id),
            members: i.map_or(vec![], |i| i.group_members.clone()),
        })
    });
    m.add_method("GetRaidByID", |lua, l, id: u32| {
        let found = l
            .host
            .entities(EntKind::Client)
            .into_iter()
            .filter_map(|r| l.host.mob(r.id))
            .find(|i| id != 0 && i.raid_id == id);
        lua.create_userdata(crate::api::Raid {
            host: l.host.clone(),
            id: found.as_ref().map_or(0, |i| i.raid_id),
            members: found.map_or(vec![], |i| i.raid_members.clone()),
        })
    });
    m.add_method("SignalAllClients", |_, l, signal: i32| {
        for r in l.host.entities(EntKind::Client) {
            l.host.act(HostAction::SignalClient {
                client: r.id,
                signal,
            });
        }
        Ok(())
    });
    m.add_method("SignalMobsByNPCID", |_, l, (npc_id, signal): (u32, i32)| {
        for r in l.host.entities(EntKind::Npc) {
            if l.host.npc_type_id(r.id) == npc_id {
                l.host.act(HostAction::SignalNpc { npc: r.id, signal });
            }
        }
        Ok(())
    });
    // MessageStatus(guild_id, min_status, type, message): the clients of the guild (0 = any) with that status
    m.add_method(
        "MessageStatus",
        |_, l, (guild, min_status, ty, msg): (u32, i32, u32, String)| {
            for r in l.host.entities(EntKind::Client) {
                if l.host
                    .mob(r.id)
                    .is_some_and(|i| (guild == 0 || i.guild_id == guild) && i.admin >= min_status)
                {
                    l.host.mob_message(r.id, ty, &msg);
                }
            }
            Ok(())
        },
    );
    m.add_method("RemoveNumbers", |_, _, name: String| {
        Ok(remove_numbers(&name))
    });
    m.add_method("MakeNameUnique", |_, l, name: String| {
        let mut names = vec![];
        for k in [EntKind::Npc, EntKind::Client] {
            for r in l.host.entities(k) {
                if let Some(i) = l.host.mob(r.id) {
                    names.push(i.name.clone());
                }
            }
        }
        Ok(make_name_unique(&name, &names))
    });
    // Fighting(who): an NPC has it on its hate list; CanAddHateForMob(who): at most 2 NPCs have
    m.add_method("Fighting", |_, l, who: Option<AnyUserData>| {
        let who = who.and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r.id));
        Ok(who.is_some_and(|w| {
            l.host
                .entities(EntKind::Npc)
                .into_iter()
                .any(|r| l.host.mob(r.id).is_some_and(|i| i.hate_list.contains(&w)))
        }))
    });
    m.add_method("CanAddHateForMob", |_, l, who: Option<AnyUserData>| {
        let who = who.and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r.id));
        let count = who.map_or(0, |w| {
            l.host
                .entities(EntKind::Npc)
                .into_iter()
                .filter(|r| l.host.mob(r.id).is_some_and(|i| i.hate_list.contains(&w)))
                .count()
        });
        Ok(count <= 2)
    });
    // what the zone has to do: DoubleAggro, HalveAggro, RemoveFromHateLists, RemoveFromTargets,
    // ReplaceWithTarget, DeleteNPCCorpses, DeletePlayerCorpses
    for (name, op) in [
        ("DoubleAggro", ListOp::DoubleAggro as fn(u32) -> ListOp),
        ("HalveAggro", ListOp::HalveAggro),
        ("RemoveFromHateLists", ListOp::RemoveFromHateLists),
        ("RemoveFromTargets", ListOp::RemoveFromTargets),
    ] {
        m.add_method(name, move |_, l, who: Option<AnyUserData>| {
            if let Some(w) = who
                .and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r))
                .filter(|w| w.kind != EntKind::Null)
            {
                l.host.act(HostAction::ListOp(op(w.id)));
            }
            Ok(())
        });
    }
    m.add_method(
        "ReplaceWithTarget",
        |_, l, (old, new): (Option<AnyUserData>, Option<AnyUserData>)| {
            let id = |o: Option<AnyUserData>| {
                o.and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r))
                    .filter(|r| r.kind != EntKind::Null)
                    .map(|r| r.id)
            };
            // the C++ returns on a null new target and dereferences a null old one only when a list holds it
            if let (Some(old), Some(new)) = (id(old), id(new)) {
                l.host
                    .act(HostAction::ListOp(ListOp::ReplaceWithTarget { old, new }));
            }
            Ok(())
        },
    );
    for (name, player) in [("DeleteNPCCorpses", false), ("DeletePlayerCorpses", true)] {
        m.add_method(name, move |_, l, ()| {
            let n = l
                .host
                .entities(EntKind::Corpse)
                .into_iter()
                .filter(|r| l.host.mob(r.id).is_some_and(|i| i.player_corpse == player))
                .count() as u32;
            l.host.act(HostAction::ListOp(if player {
                ListOp::DeletePlayerCorpses
            } else {
                ListOp::DeleteNpcCorpses
            }));
            Ok(n)
        });
    }
    // ChannelMessage(from, channel, language, message)
    m.add_method(
        "ChannelMessage",
        |_, l, (from, channel, language, message): (AnyUserData, u8, u8, String)| {
            if let Ok(f) = from.borrow::<Ent>()
                && f.r.kind != EntKind::Null
            {
                l.host.act(HostAction::ListOp(ListOp::ChannelMessage {
                    from: f.r.id,
                    channel,
                    language,
                    message,
                }));
            }
            Ok(())
        },
    );
    m.add_method("ClearClientPetitionQueue", |_, l, ()| {
        l.host
            .act(HostAction::ListOp(ListOp::ClearClientPetitionQueue));
        Ok(())
    });
}

/// (Mob::GetCloseMobList is this list for the mob)
/// `EntityList::GetCloseMobList(mob)` (the `m_close_mobs` of `EntityList::ScanCloseMobs`, taken fresh: each
/// mob within `Range:MobCloseScanDistance` or with an aggro range that reaches it, the mob itself too),
/// then the `Lua_Mob` / `Lua_EntityList` filters: within `distance` (`CalculateDistance`), not the mob itself.
pub(crate) fn close_mobs(
    host: &dyn crate::host::QuestHost,
    me: u32,
    distance: Option<f32>,
    ignore_self: bool,
) -> Vec<EntRef> {
    let Some(at) = host.mob(me).map(|i| i.pos) else {
        return vec![];
    };
    let scan = host
        .rule("Range:MobCloseScanDistance")
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(600.0);
    let mut all = host.entities(EntKind::Npc);
    all.extend(host.entities(EntKind::Client));
    all.sort_by_key(|r| r.id);
    all.into_iter()
        .filter(|r| !(ignore_self && r.id == me))
        .filter(|r| {
            let Some(i) = host.mob(r.id) else {
                return false;
            };
            let d = (0..3)
                .map(|k| (i.pos[k] - at[k]).powi(2))
                .sum::<f32>()
                .sqrt();
            let aggro = || host.mob_get(r.id, "GetAggroRange", [0.0; 2]).unwrap_or(0.0) as f32;
            (d <= scan || aggro() >= scan) && distance.is_none_or(|max| d <= max)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_helpers_follow_the_c_functions() {
        assert_eq!(remove_numbers("Guard_a12b3"), "Guard_ab");
        let names = vec![
            "Guard001".to_string(),
            "guard000".into(),
            "Guard2".into(),
            "Guardian".into(),
        ];
        // 000, 001 and 002 are used (a name that is not number-only after the prefix does not count)
        assert_eq!(make_name_unique("Guard", &names), "Guard003");
        assert_eq!(make_name_unique("Nobody", &names), "Nobody000");
        // a suffix outside 0..300 is ignored (fixed vs C++)
        assert_eq!(
            make_name_unique("Guard", &["Guard999".to_string()]),
            "Guard000"
        );
    }

    #[test]
    fn ids_stop_at_the_first_non_number() {
        let lua = mlua::Lua::new();
        let t: Value = lua.load("return {5, 6, 7.0, nil, 9}").eval().unwrap();
        assert_eq!(ids(&t), Some(vec![5, 6, 7]));
        assert_eq!(ids(&Value::Nil), None);
    }
}
