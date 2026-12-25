//! The Mob, Client and NPC methods.

use super::*;

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    macro_rules! read {
        ($name:literal, $default:expr, |$i:ident| $body:expr) => {
            m.add_method($name, |_, e, ()| Ok(info(e).map_or($default, |$i| $body)));
        };
    }
    read!("GetX", 0.0f32, |i| i.pos[0]);
    read!("GetY", 0.0f32, |i| i.pos[1]);
    read!("GetZ", 0.0f32, |i| i.pos[2]);
    read!("GetHeading", 0.0f32, |i| i.pos[3]);
    // GetSTR .. GetCHA: a client's base plus item bonuses (the host), an NPC's type values
    for (name, idx, key) in [
        ("GetSTR", 0usize, "str"),
        ("GetSTA", 1, "sta"),
        ("GetDEX", 2, "dex"),
        ("GetAGI", 3, "agi"),
        ("GetINT", 4, "int"),
        ("GetWIS", 5, "wis"),
        ("GetCHA", 6, "cha"),
    ] {
        m.add_method(name, move |_, e, ()| {
            Ok(match e.r.kind {
                EntKind::Client => e.host.client_stat(e.r.id, idx),
                _ => info(e).map_or(0, |i| npc_stat(&i, key) as i32),
            })
        });
    }
    // GetMR .. GetDR: the totals the resist checks use; a dying NPC is gone from the zone and keeps its own
    for (name, key) in [
        ("GetMR", "mr"),
        ("GetFR", "fr"),
        ("GetCR", "cr"),
        ("GetPR", "pr"),
        ("GetDR", "dr"),
    ] {
        m.add_method(name, move |_, e, ()| {
            Ok(info(e).map_or(0, |i| {
                e.host
                    .mob_get(e.r.id, name, [0.0; 2])
                    .map_or_else(|| npc_stat(&i, key) as i32, |v| v as i32)
            }))
        });
    }
    read!("GetTexture", 0i32, |i| i32::from(i.texture));
    read!("GetHelmTexture", 0i32, |i| i32::from(i.helmtexture));
    read!("GetFollowID", 0u32, |i| i.follow_id);
    read!("GetCopper", 0u32, |i| i.coin[0]);
    read!("GetSilver", 0u32, |i| i.coin[1]);
    read!("GetGold", 0u32, |i| i.coin[2]);
    read!("GetPlatinum", 0u32, |i| i.coin[3]);
    read!("GetCarriedMoney", 0u64, |i| i.carried_money);
    read!("GetAllMoney", 0u64, |i| i.all_money);
    read!("GetMaxMana", 0i64, |i| i.max_mana);
    read!("GetMaxEndurance", 0i64, |i| i.max_end);
    read!("IsSitting", false, |i| i.posture == 1);
    read!("GetEyeColor1", 0i32, |i| i32::from(i.eyes[0]));
    read!("GetEyeColor2", 0i32, |i| i32::from(i.eyes[1]));
    read!("GetBeard", 0i32, |i| i32::from(i.beard));
    read!("GetDrakkinHeritage", 0u32, |i| i.drakkin[0]);
    read!("GetDrakkinTattoo", 0u32, |i| i.drakkin[1]);
    read!("GetDrakkinDetails", 0u32, |i| i.drakkin[2]);
    read!("GetSpentAA", 0u32, |i| i.aa_spent);
    read!("GetDeityBitmask", 0u32, |i| i.deity_bitmask);
    read!("GetRaceBitmask", 0u32, |i| u32::from(i.race_bit));
    read!("IsRunning", false, |i| i.running);
    read!("GetHairColor", 0i32, |i| i32::from(i.look[0]));
    read!("GetHairStyle", 0i32, |i| i32::from(i.look[1]));
    read!("GetBeardColor", 0i32, |i| i32::from(i.look[2]));
    read!("GetLuclinFace", 0i32, |i| i32::from(i.look[3]));
    read!("GetWaypointX", 0.0f32, |i| i.cur_wp[0]);
    read!("GetWaypointY", 0.0f32, |i| i.cur_wp[1]);
    read!("GetWaypointZ", 0.0f32, |i| i.cur_wp[2]);
    read!("GetWaypointH", 0.0f32, |i| i.cur_wp[3]);
    read!("GetWaypointPause", 0.0f32, |i| i.cur_wp_pause as f32);
    read!("GetWaypointID", 0i32, |i| i.cur_wp_id);
    read!("GetSpawnPointX", 0.0f32, |i| i.spawn_point[0]);
    read!("GetSpawnPointY", 0.0f32, |i| i.spawn_point[1]);
    read!("GetSpawnPointZ", 0.0f32, |i| i.spawn_point[2]);
    read!("GetSpawnPointH", 0.0f32, |i| i.spawn_point[3]);
    read!("GetMaxHP", 0i64, |i| i.max_hp);
    read!("GetRace", 0u16, |i| i.race);
    read!("GetClass", 0u8, |i| i.class);
    // GetClassIDName(class, level 1): the base class names
    read!("GetClassName", String::new(), |i| class_name(i.class)
        .to_string());
    read!("GetGender", 0u8, |i| i.gender);
    read!("GetDeity", 0u32, |i| i.deity);
    read!("GetBaseRace", 0u16, |i| i.base_race);
    read!("GetBodyType", 0u8, |i| i.bodytype);
    read!("GetSize", 0.0f32, |i| i.size);
    read!("GetGrid", 0i32, |i| i.grid);
    read!("IsEngaged", false, |i| i.engaged);
    read!("IsPet", false, |i| i.is_pet);
    read!("GetHPRatio", 0.0f32, |i| if i.max_hp > 0 {
        i.hp as f32 * 100.0 / i.max_hp as f32
    } else {
        0.0
    });
    // CountHateList([cond]): the server's Lua version counts the entries `cond(ent, hate, damage,
    // frenzy)` accepts (all of them without one)
    m.add_method("CountHateList", |lua, e, cond: Option<mlua::Function>| {
        let i = info(e).unwrap_or_default();
        let Some(cond) = cond else {
            return Ok(i.hate_list.len());
        };
        let mut n = 0;
        for &(id, damage, hate) in &i.hate_entries {
            let ent = mk(lua, &e.host, kind_of(&e.host, id))?;
            let v: Value = cond.call((ent, hate, damage, false))?;
            if !matches!(v, Value::Nil | Value::Boolean(false)) {
                n += 1;
            }
        }
        Ok(n)
    });
    // NPC::CountLoot: the number of loot entries
    read!("CountLoot", 0usize, |i| i.loot.len());
    read!("GetLoottableID", 0u32, |i| i.loottable_id);
    m.add_method("GetLootItemIDBySlot", |_, e, slot: u16| {
        Ok(info(e).map_or(0, |i| {
            i.loot.iter().find(|l| l.1 == slot).map_or(0, |l| l.0)
        }))
    });
    m.add_method("GetFirstLootSlotByItemID", |_, e, item_id: u32| {
        Ok(info(e).map_or(0, |i| {
            i.loot.iter().find(|l| l.0 == item_id).map_or(0, |l| l.1)
        }))
    });
    m.add_method("GetCleanName", |_, e, ()| {
        Ok(match dying_corpse_name(e) {
            Some(name) => clean_name(&name),
            None => info(e).map_or_else(String::new, |i| clean_name(&i.name)),
        })
    });
    read!("GetPrimaryFaction", 0i32, |i| i.primary_faction);
    m.add_method("SetRunning", |_, e, running: bool| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::SetRunning {
                id: e.r.id,
                running,
            });
        }
        Ok(())
    });
    m.add_method("ModifyNPCStat", |_, e, (stat, value): (String, String)| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::ModifyNpcStat {
                id: e.r.id,
                stat,
                value,
            });
        }
        Ok(())
    });
    m.add_method("ID", |_, e, ()| {
        Ok(if e.r.kind != EntKind::Null { e.r.id } else { 0 })
    });
    m.add_method("IsClient", |_, e, ()| Ok(e.r.kind == EntKind::Client));
    // Bot::IsNPC() is false
    m.add_method("IsNPC", |_, e, ()| {
        Ok(e.r.kind == EntKind::Npc && e.host.mob(e.r.id).is_none_or(|i| i.bot_id == 0))
    });
    m.add_method("IsCorpse", |_, e, ()| Ok(e.r.kind == EntKind::Corpse));
    // Corpse:Delete(): Corpse::Delete
    m.add_method("Delete", |_, e, ()| {
        if e.r.kind == EntKind::Corpse {
            e.host.act(HostAction::CorpseDelete { corpse: e.r.id });
        }
        Ok(())
    });
    // IsPlayerCorpse / IsNPCCorpse: a corpse's owner kind
    m.add_method("IsPlayerCorpse", |_, e, ()| {
        Ok(e.r.kind == EntKind::Corpse && info(e).is_some_and(|i| i.player_corpse))
    });
    m.add_method("IsNPCCorpse", |_, e, ()| {
        Ok(e.r.kind == EntKind::Corpse && info(e).is_some_and(|i| !i.player_corpse))
    });
    // Cast*: the same pointer as the other class; a wrong kind is a null object
    for (name, kind) in [
        ("CastToClient", EntKind::Client),
        ("CastToNPC", EntKind::Npc),
    ] {
        m.add_method(name, move |lua, e, ()| {
            let r = if e.r.kind == kind { e.r } else { null() };
            mk(lua, &e.host, r)
        });
    }
    m.add_method("CastToMob", |lua, e, ()| mk(lua, &e.host, e.r));
    m.add_method("GetTarget", |lua, e, ()| {
        let t = info(e).map_or(0, |i| i.target);
        mk(
            lua,
            &e.host,
            if t == 0 { null() } else { kind_of(&e.host, t) },
        )
    });
    // GetDefaultRaceSize([race[, gender]]): the mob's own race / gender when not given
    m.add_method(
        "GetDefaultRaceSize",
        |_, e, (race, gender): (Option<i32>, Option<i32>)| {
            let i = info(e);
            let race = race
                .filter(|r| *r > 0)
                .unwrap_or(i.as_ref().map_or(0, |i| i32::from(i.race)));
            let gender = gender
                .filter(|g| *g >= 0)
                .unwrap_or(i.as_ref().map_or(0, |i| i32::from(i.gender)));
            Ok(e.host.default_race_size(race, gender))
        },
    );
    m.add_method(
        "FindGroundZ",
        |_, e, (x, y, off): (f32, f32, Option<f32>)| {
            Ok(e.host.find_ground_z(e.r.id, x, y, off.unwrap_or(0.0)))
        },
    );
    // CheckLoS(other) / CheckLoSToLoc(x, y, z[, mob_size = 6]): Mob::CheckLosFN (a null mob: false)
    m.add_method("CheckLoS", |_, e, other: Option<AnyUserData>| {
        let to = other
            .and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
            .filter(|t| t.kind != EntKind::Null);
        Ok(match to {
            Some(t) if e.r.kind != EntKind::Null => {
                e.host.check_los(e.r.id, crate::host::LosTarget::Mob(t.id))
            }
            _ => false,
        })
    });
    m.add_method(
        "CheckLoSToLoc",
        |_, e, (x, y, z, size): (f64, f64, f64, Option<f64>)| {
            if e.r.kind == EntKind::Null {
                return Ok(false);
            }
            Ok(e.host.check_los(
                e.r.id,
                crate::host::LosTarget::Loc {
                    pos: [x as f32, y as f32, z as f32],
                    size: size.map_or(6.0, |s| s as f32),
                },
            ))
        },
    );
    m.add_method("GetOwner", |lua, e, ()| {
        // a bot's owner is the client of its owner's character (`Bot::GetOwner`)
        if let Some(i) = info(e).filter(|i| i.bot_id != 0) {
            let r = crate::bot_api::client_of(&e.host, i.bot_owner_character_id);
            return mk(lua, &e.host, r);
        }
        let mut t = info(e).map_or(0, |i| i.owner);
        if t == 0 {
            // a swarm pet has no owner id; its swarm info has the owner (`Mob::GetOwner`)
            t = (e.host.mob_get(e.r.id, "GetSwarmOwner", [0.0; 2])).map_or(0, |v| v as u32);
        }
        mk(
            lua,
            &e.host,
            if t == 0 { null() } else { kind_of(&e.host, t) },
        )
    });
    m.add_method(
        "CloneAppearance",
        |_, e, (other, clone_name): (Option<AnyUserData>, Option<bool>)| {
            let other = other
                .and_then(|o| o.borrow::<Ent>().ok().map(|o| o.r.id))
                .unwrap_or(0);
            if e.r.kind != EntKind::Null && other != 0 {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::CloneAppearance {
                        other,
                        clone_name: clone_name.unwrap_or(false),
                    },
                });
            }
            Ok(())
        },
    );
    // GetBuffStatValueBySlot / BySpell(slot | spell, identifier): luabind binds them as void, so a script
    // always gets nothing back
    m.add_method("GetBuffStatValueBySlot", |_, _, _: (u8, String)| Ok(()));
    m.add_method("GetBuffStatValueBySpell", |_, _, _: (i32, String)| Ok(()));
    // GetBucketKey(): the Lua binding answers an empty string, as in the C++
    m.add_method("GetBucketKey", |_, _, ()| Ok(String::new()));
    // GetHateList(): { entries = {{ent = , damage = , hate = , frenzy = }, ...} }
    m.add_method("GetHateList", |lua, e, ()| {
        let t = lua.create_table()?;
        let entries = lua.create_table()?;
        for (k, (id, damage, hate)) in info(e)
            .map_or(vec![], |i| i.hate_entries.clone())
            .into_iter()
            .enumerate()
        {
            let h = lua.create_table()?;
            h.set("ent", mk(lua, &e.host, kind_of(&e.host, id))?)?;
            h.set("damage", damage)?;
            h.set("hate", hate)?;
            h.set("frenzy", false)?;
            h.set("null", false)?;
            h.set("valid", true)?;
            entries.set(k + 1, h)?;
        }
        crate::api::iterable(lua, &entries)?;
        t.set("entries", entries)?;
        Ok(t)
    });
    // SetHate(other[, hate[, damage]])
    m.add_method(
        "SetHate",
        |_, e, (o, hate, damage): (AnyUserData, Option<i64>, Option<i64>)| {
            let Some(t) = o
                .borrow::<Ent>()
                .ok()
                .map(|t| t.r)
                .filter(|t| t.kind != EntKind::Null)
            else {
                return Ok(());
            };
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::SetHate {
                        target: t.id,
                        hate: hate.unwrap_or(0),
                        damage: damage.unwrap_or(0),
                    },
                });
            }
            Ok(())
        },
    );
    // CalculateDistance(x, y, z) or CalculateDistance(mob): the 3D distance (Mob::CalculateDistance, waypoints.cpp:596)
    m.add_method("CalculateDistance", |_, e, a: Variadic<Value>| {
        let Some(me) = info(e) else { return Ok(0.0) };
        if let Some(Value::UserData(o)) = a.first() {
            let other = o.borrow::<Ent>().ok().and_then(|t| e.host.mob(t.r.id));
            return Ok(other.map_or(0.0, |t| dist(me.pos, t.pos[0], t.pos[1], Some(t.pos[2]))));
        }
        let n = |i: usize| a.get(i).map_or(0.0, num) as f32;
        Ok(dist(me.pos, n(0), n(1), Some(n(2))))
    });
    m.add_method("HasItem", |_, e, id: u32| {
        // NPC::HasItem: an item of the loot
        if e.r.kind == EntKind::Npc {
            return Ok(id != 0 && info(e).is_some_and(|i| i.loot.iter().any(|l| l.0 == id)));
        }
        // Corpse::HasItem: an item of the loot
        if e.r.kind == EntKind::Corpse {
            let items = e.host.corpse_info(e.r.id).map(|c| c.items);
            return Ok(id != 0 && items.is_some_and(|v| v.iter().any(|i| i.0 == id)));
        }
        client_only(e, "HasItem")?;
        Ok(e.host.client_has_item(e.r.id, id))
    });
    m.add_method("CountItem", |_, e, id: u32| {
        // NPC::CountItem: as the corpse's, over the NPC's loot
        if e.r.kind == EntKind::Npc {
            let Some(i) = info(e) else { return Ok(0) };
            let charges = i.loot_charges.iter().chain(std::iter::repeat(&0));
            return Ok(i
                .loot
                .iter()
                .zip(charges)
                .filter(|(l, _)| id != 0 && l.0 == id)
                .map(|(_, &n)| u32::from(n.max(1)))
                .sum());
        }
        // Corpse::CountItem: a stack of the loot counts its charges, anything else 1
        if e.r.kind == EntKind::Corpse {
            let Some(c) = e.host.corpse_info(e.r.id) else {
                return Ok(0);
            };
            let charges = c.charges.iter().chain(std::iter::repeat(&0));
            return Ok(c
                .items
                .iter()
                .zip(charges)
                .filter(|(i, _)| id != 0 && i.0 == id)
                .map(|(_, &n)| u32::from(n.max(1)))
                .sum());
        }
        client_only(e, "CountItem")?;
        Ok(e.host.client_count_item(e.r.id, id))
    });
    m.add_method("GetGMStatus", |_, e, ()| {
        client_only(e, "GetGMStatus")?;
        Ok(info(e).map_or(0, |i| i.admin))
    });
    // EnableTitleSet(title_set): Client::EnableTitle, as eq.enable_title for this client
    m.add_method("EnableTitleSet", |_, e, set: i32| {
        client_only(e, "EnableTitleSet")?;
        if let Some(i) = info(e) {
            e.host.data_call(DataCall::TitleEnable {
                char_id: i.character_id,
                title_set: set,
            });
        }
        Ok(())
    });
    m.add_method("Admin", |_, e, ()| {
        client_only(e, "Admin")?;
        Ok(info(e).map_or(0, |i| i.admin))
    });
    m.add_method("GetFeigned", |_, e, ()| {
        client_only(e, "GetFeigned")?;
        Ok(info(e).is_some_and(|i| i.feigned))
    });
    m.add_method("GetGM", |_, e, ()| {
        client_only(e, "GetGM")?;
        Ok(info(e).is_some_and(|i| i.gm))
    });
    m.add_method("IsTaskActive", |_, e, task: i64| {
        client_only(e, "IsTaskActive")?;
        Ok(info(e).is_some_and(|i| i.tasks_active.iter().any(|&t| i64::from(t) == task)))
    });
    m.add_method("IsTaskCompleted", |_, e, task: i64| {
        client_only(e, "IsTaskCompleted")?;
        Ok(info(e).is_some_and(|i| i.tasks_completed.iter().any(|&t| i64::from(t) == task)))
    });
    m.add_method(
        "IsTaskActivityActive",
        |_, e, (task, activity): (i64, i64)| {
            client_only(e, "IsTaskActivityActive")?;
            Ok(info(e).is_some_and(|i| {
                i.task_activities_active
                    .iter()
                    .any(|&(t, a)| i64::from(t) == task && i64::from(a) == activity)
            }))
        },
    );
    // AddLevelBasedExp([percent[, max_level[, ignore_mods]]]): percent defaults to 100
    m.add_method("GetCharacterFactionLevel", |_, e, faction: i32| {
        client_only(e, "GetCharacterFactionLevel")?;
        Ok(if faction <= 0 {
            0
        } else {
            info(e).map_or(0, |i| {
                i.char_factions
                    .iter()
                    .find(|f| f.0 == faction)
                    .map_or(0, |f| f.1)
            })
        })
    });
    m.add_method("GetModCharacterFactionLevel", |_, e, faction: i32| {
        client_only(e, "GetModCharacterFactionLevel")?;
        Ok(e.host.client_mod_faction_level(e.r.id, faction))
    });
    m.add_method("GetPVP", |_, e, ()| {
        client_only(e, "GetPVP")?;
        Ok(info(e).is_some_and(|i| i.pvp))
    });
    m.add_method("SetPVP", |_, e, on: bool| {
        client_only(e, "SetPVP")?;
        e.host.act(HostAction::SetPvp { client: e.r.id, on });
        Ok(())
    });
    m.add_method("SendPath", |_, e, other: Option<AnyUserData>| {
        client_only(e, "SendPath")?;
        let target = other
            .and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
            .filter(|t| t.kind != EntKind::Null)
            .map(|t| t.id);
        e.host.act(HostAction::SendPath {
            client: e.r.id,
            target,
        });
        Ok(())
    });
    m.add_method("GrantPetNameChange", |_, e, ()| {
        client_only(e, "GrantPetNameChange")?;
        e.host
            .act(HostAction::GrantPetNameChange { client: e.r.id });
        Ok(())
    });
    m.add_method(
        "AddLevelBasedExp",
        |_, e, (pct, max, ign): (Option<u8>, Option<u8>, Option<bool>)| {
            client_only(e, "AddLevelBasedExp")?;
            e.host.act(HostAction::AddLevelBasedExp {
                client: e.r.id,
                percent: pct.unwrap_or(100),
                max_level: max.unwrap_or(0),
                ignore_mods: ign.unwrap_or(false),
            });
            Ok(())
        },
    );
    m.add_method(
        "UpdateTaskActivity",
        |_, e, (task, activity, count): (u32, i64, i32)| {
            client_only(e, "UpdateTaskActivity")?;
            // an activity below 0 is refused like upstream's sanity check
            if let Ok(activity_id) = u32::try_from(activity) {
                e.host.act(HostAction::TaskActivity {
                    client: e.r.id,
                    task_id: task,
                    activity_id,
                    count,
                });
            }
            Ok(())
        },
    );
    m.add_method("CharacterID", |_, e, ()| {
        client_only(e, "CharacterID")?;
        Ok(info(e).map_or(0, |i| i.character_id))
    });
    m.add_method("AccountName", |_, e, ()| {
        client_only(e, "AccountName")?;
        Ok(info(e).map(|i| i.account_name.clone()).unwrap_or_default())
    });
    m.add_method("AccountID", |_, e, ()| {
        client_only(e, "AccountID")?;
        Ok(info(e).map_or(0, |i| i.account_id))
    });
    read!("GetSp2", 0u32, |i| i.spawn_group_id);
    // NPC::GetSpawnPointID: the spawn2 id (0 without respawn2)
    read!("GetSpawnPointID", 0u32, |i| i.spawn_point_id);
    read!("GetGuardPointX", 0.0f32, |i| i.guard_point[0]);
    read!("GetGuardPointY", 0.0f32, |i| i.guard_point[1]);
    read!("GetGuardPointZ", 0.0f32, |i| i.guard_point[2]);
    // GetRaceIDName / GetClassIDName of the zone crate's tables come through the host
    m.add_method("GetRaceName", |_, e, ()| {
        Ok(info(e).map_or(String::new(), |i| e.host.race_name(i.race)))
    });
    m.add_method("GetBaseRaceName", |_, e, ()| {
        Ok(info(e).map_or(String::new(), |i| e.host.race_name(i.base_race)))
    });
    m.add_method("GetClassName", |_, e, ()| {
        Ok(info(e).map_or(String::new(), |i| {
            // the zone host knows the names; the built-in table covers a host without them
            let n = e.host.class_name(i.class);
            if n.is_empty() {
                class_name(i.class).to_string()
            } else {
                n
            }
        }))
    });
    // Client::GuildRank, IsStanding, IsCrouching
    m.add_method("GuildRank", |_, e, ()| {
        Ok(info(e).map_or(0, |i| i64::from(i.guild_rank)))
    });
    m.add_method("IsStanding", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.posture == 0))
    });
    m.add_method("IsCrouching", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.posture == 2))
    });
    // Client::GetWeight, Hungry, Thirsty (a GM or a server without the food requirement is never
    // hungry)
    m.add_method("GetWeight", |_, e, ()| {
        Ok(info(e).map_or(0, |i| i.weight as u32))
    });
    for (name, thirst) in [("Hungry", false), ("Thirsty", true)] {
        m.add_method(name, move |_, e, ()| {
            let required = matches!(
                e.host.rule("Character:EnableFoodRequirement").as_deref(),
                Some("true" | "1")
            );
            Ok(info(e).is_some_and(|i| {
                !i.gm && required && (if thirst { i.thirst } else { i.hunger }) <= 3000
            }))
        });
    }
    // Mob::GetItemBonuses / GetSpellBonuses / GetAABonuses
    for (name, kind) in [
        ("GetItemBonuses", 0u8),
        ("GetSpellBonuses", 1),
        ("GetAABonuses", 2),
    ] {
        m.add_method(name, move |lua, e, ()| {
            let b = (e.r.kind != EntKind::Null)
                .then(|| e.host.stat_bonuses(e.r.id, kind))
                .flatten();
            lua.create_userdata(crate::stat_bonuses_api::LuaStatBonuses(b))
        });
    }
    // Mob::IsRooted / IsStunned / IsFeared / IsMezzed / IsSilenced / IsAmnesiad / DivineAura / IsEnraged
    for (name, bit) in [
        ("IsRooted", crate::host::STATE_ROOTED),
        ("IsStunned", crate::host::STATE_STUNNED),
        ("IsFeared", crate::host::STATE_FEARED),
        ("IsMezzed", crate::host::STATE_MEZZED),
        ("IsSilenced", crate::host::STATE_SILENCED),
        ("IsAmnesiad", crate::host::STATE_AMNESIAC),
        ("DivineAura", crate::host::STATE_DIVINE_AURA),
        ("IsDead", crate::host::STATE_DEAD),
        ("IsLD", crate::host::STATE_LINKDEAD),
        ("IsInAGuild", crate::host::STATE_IN_GUILD),
        ("IsDueling", crate::host::STATE_DUELING),
        ("IsEXPEnabled", crate::host::STATE_EXP_ENABLED),
        ("IsAutoAttackEnabled", crate::host::STATE_AUTO_ATTACK),
        ("IsEnraged", crate::host::STATE_ENRAGED),
    ] {
        m.add_method(name, move |_, e, ()| {
            Ok(info(e).is_some_and(|i| i.state & bit != 0))
        });
    }
    // ---- state changes of one mob (HostAction::MobOp) ----
    let op = |e: &Ent, op: MobOp| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp { id: e.r.id, op });
        }
    };
    m.add_method(
        "SetSpecialAbility",
        move |_, e, (ability, level): (i32, i32)| {
            op(e, MobOp::SetSpecialAbility { ability, level });
            Ok(())
        },
    );
    m.add_method(
        "SetSpecialAbilityParam",
        move |_, e, (ability, param, value): (i32, i32, i32)| {
            op(
                e,
                MobOp::SetSpecialAbilityParam {
                    ability,
                    param,
                    value,
                },
            );
            Ok(())
        },
    );
    // MessageString(type, string_id[, distance]) and its alias Message_StringID
    for name in ["MessageString", "Message_StringID"] {
        m.add_method(
            name,
            move |_, e, (typ, string_id, distance): (u32, u32, Option<u32>)| {
                op(
                    e,
                    MobOp::MessageString {
                        typ,
                        string_id,
                        distance: distance.unwrap_or(0),
                    },
                );
                Ok(())
            },
        );
    }
    // SetFlurryChance(value) is SetSpecialAbilityParam(Flurry, 0, value)
    m.add_method("SetFlurryChance", move |_, e, value: i32| {
        op(
            e,
            MobOp::SetSpecialAbilityParam {
                ability: 5,
                param: 0,
                value,
            },
        );
        Ok(())
    });
    m.add_method(
        "ModSkillDmgTaken",
        move |_, e, (skill, value): (i32, i32)| {
            op(e, MobOp::ModSkillDmgTaken { skill, value });
            Ok(())
        },
    );
    m.add_method("TempName", move |_, e, name: Option<String>| {
        op(e, MobOp::TempName(name));
        Ok(())
    });
    m.add_method(
        "SetBodyType",
        move |_, e, (bodytype, overwrite_orig): (u8, Option<bool>)| {
            op(
                e,
                MobOp::SetBodyType {
                    bodytype,
                    overwrite_orig: overwrite_orig.unwrap_or(false),
                },
            );
            Ok(())
        },
    );
    m.add_method(
        "ChangeSize",
        move |_, e, (size, unrestricted): (f32, Option<bool>)| {
            op(
                e,
                MobOp::ChangeSize {
                    size,
                    unrestricted: unrestricted.unwrap_or(false),
                },
            );
            Ok(())
        },
    );
    // SaveGuardSpot(), SaveGuardSpot(clear), SaveGuardSpot(x, y, z, heading): an NPC's
    m.add_method("SaveGuardSpot", move |_, e, a: Variadic<Value>| {
        if e.r.kind != EntKind::Npc {
            return Ok(());
        }
        let n = |v: Option<&Value>| match v {
            Some(Value::Number(n)) => *n as f32,
            Some(Value::Integer(i)) => *i as f32,
            _ => 0.0,
        };
        let (pos, clear) = if a.len() >= 4 {
            (
                Some([n(a.first()), n(a.get(1)), n(a.get(2)), n(a.get(3))]),
                false,
            )
        } else {
            (None, matches!(a.first(), Some(Value::Boolean(true))))
        };
        op(e, MobOp::SaveGuardSpot { pos, clear });
        Ok(())
    });
    // SendIllusionPacket({race = , gender = , texture = , ...}): a table of what to change
    m.add_method("SendIllusionPacket", |_, e, t: Option<mlua::Table>| {
        let Some(t) = t else { return Ok(()) };
        if e.r.kind == EntKind::Null {
            return Ok(());
        }
        fn get<T: mlua::FromLua>(t: &mlua::Table, k: &str) -> Option<T> {
            t.get::<Option<T>>(k).ok().flatten()
        }
        e.host.act(HostAction::Illusion {
            id: e.r.id,
            args: crate::host::IllusionArgs {
                race: get(&t, "race"),
                gender: get(&t, "gender"),
                texture: get(&t, "texture"),
                helmtexture: get(&t, "helmtexture"),
                haircolor: get(&t, "haircolor"),
                beardcolor: get(&t, "beardcolor"),
                eyecolor1: get(&t, "eyecolor1"),
                eyecolor2: get(&t, "eyecolor2"),
                hairstyle: get(&t, "hairstyle"),
                luclinface: get(&t, "luclinface"),
                beard: get(&t, "beard"),
                drakkin_heritage: get(&t, "drakkin_heritage"),
                drakkin_tattoo: get(&t, "drakkin_tattoo"),
                drakkin_details: get(&t, "drakkin_details"),
                size: get(&t, "size"),
            },
        });
        Ok(())
    });
    // SpellFinished(spell_id, target[, slot[, mana_used[, inventory_slot[, resist_adjust[, proc]]]]]): the spell lands at
    // once (lua_mob.cpp:945 .. 973); the resist adjust (default 0) and the proc flag are kept
    m.add_method(
        "SpellFinished",
        |_, e, (spell, target, rest): (u32, Option<AnyUserData>, Variadic<Value>)| {
            let Some(t) = target
                .and_then(|t| t.borrow::<Ent>().ok().map(|t| t.r))
                .filter(|t| t.kind != EntKind::Null)
            else {
                return Ok(false);
            };
            if e.r.kind == EntKind::Null || !e.host.is_valid_spell(spell) {
                return Ok(false);
            }
            // the arguments after the target: slot, mana_used, inventory_slot, resist_adjust, proc
            let int = |i: usize, default: i32| match rest.get(i) {
                Some(Value::Integer(n)) => *n as i32,
                Some(Value::Number(n)) => *n as i32,
                _ => default,
            };
            // the C++ defaults: CastingSlot::Item (22), no mana
            let (slot, mana_used, resist_adjust) = (int(0, 22), int(1, 0), int(3, 0));
            let is_proc = matches!(rest.get(4), Some(Value::Boolean(true)));
            e.host.act(HostAction::SpellFinished {
                caster: e.r.id,
                target: t.id,
                spell,
                resist_adjust,
                is_proc,
                slot,
                mana_used,
            });
            Ok(true)
        },
    );
    m.add_method("SetHeading", |_, e, h: f32| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetHeading(h),
            });
        }
        Ok(())
    });
    // FaceTarget([mob]): a null mob means the mob's own target
    m.add_method("FaceTarget", |_, e, other: Option<AnyUserData>| {
        if e.r.kind != EntKind::Null {
            let to = other
                .and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
                .filter(|t| t.kind != EntKind::Null)
                .map(|t| t.id);
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::FaceTarget(to),
            });
        }
        Ok(())
    });
    // NPC:AddAISpell / RemoveAISpell / SetWaypointPause / SetNPCAggro
    m.add_method(
        "AddAISpell",
        |_,
         e,
         (priority, spell_id, kind, mana_cost, recast_delay, resist_adjust, min_hp, max_hp): (
            i32,
            i32,
            u32,
            i32,
            i32,
            i32,
            Option<i32>,
            Option<i32>,
        )| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::AddAiSpell {
                        priority: priority as i16,
                        spell_id: spell_id as u16,
                        kind,
                        mana_cost: mana_cost as i16,
                        recast_delay,
                        resist_adjust: resist_adjust as i16,
                        min_hp: min_hp.unwrap_or(0) as i8,
                        max_hp: max_hp.unwrap_or(0) as i8,
                    },
                });
            }
            Ok(())
        },
    );
    m.add_method("RemoveAISpell", |_, e, spell_id: i32| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::RemoveAiSpell(spell_id as u16),
            });
        }
        Ok(())
    });
    // Mob:Heal(): the HP back to the maximum
    m.add_method("Heal", |_, e, ()| {
        if let Some(i) = info(e) {
            e.host.act(HostAction::SetHp {
                id: e.r.id,
                hp: i.max_hp,
            });
        }
        Ok(())
    });
    m.add_method("CopyHateList", |_, e, to: Option<mlua::AnyUserData>| {
        let to = to
            .and_then(|o| o.borrow::<Ent>().ok().map(|o| o.r))
            .filter(|o| o.kind == EntKind::Npc);
        if let (Some(to), true) = (to, e.r.kind != EntKind::Null) {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::CopyHateList(to.id),
            });
        }
        Ok(())
    });
    m.add_method("SetInvisible", |_, e, state: i32| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetInvisible(state.clamp(0, 255) as u8),
            });
        }
        Ok(())
    });
    m.add_method(
        "BuffFadeByEffect",
        |_, e, (effect, skip): (i32, Option<i32>)| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::BuffFadeByEffect {
                        effect,
                        skip: skip.and_then(|s| usize::try_from(s).ok()),
                    },
                });
            }
            Ok(())
        },
    );
    m.add_method("SetGMStatus", |_, e, status: i32| {
        client_only(e, "SetGMStatus")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetGmStatus(status),
        });
        Ok(())
    });
    m.add_method("UpdateAdmin", |_, e, from_db: Option<bool>| {
        client_only(e, "UpdateAdmin")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::UpdateAdmin(from_db.unwrap_or(true)),
        });
        Ok(())
    });
    m.add_method("QuestReadBook", |_, e, (text, ty): (mlua::String, i32)| {
        client_only(e, "QuestReadBook")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::QuestReadBook {
                text: text.as_bytes().to_vec(),
                ty: ty as u8,
            },
        });
        Ok(())
    });
    m.add_method("ReadBookByName", |_, e, (name, ty): (String, u8)| {
        client_only(e, "ReadBookByName")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ReadBookByName { name, ty },
        });
        Ok(())
    });
    m.add_method("GetGuildPublicNote", |_, e, ()| {
        client_only(e, "GetGuildPublicNote")?;
        Ok(info(e)
            .filter(|i| i.guild_id != 0)
            .and_then(|i| {
                e.host.data_call(DataCall::GuildPublicNote {
                    char_id: i.character_id,
                })
            })
            .unwrap_or_default())
    });
    m.add_method("ResetAlternateAdvancementRank", |_, e, aa_id: i32| {
        client_only(e, "ResetAlternateAdvancementRank")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ResetAaRank(aa_id),
        });
        Ok(())
    });
    m.add_method(
        "SendOPTranslocateConfirm",
        |_, e, (caster, spell_id): (AnyUserData, i32)| {
            client_only(e, "SendOPTranslocateConfirm")?;
            let caster = caster.borrow::<Ent>()?.r.id;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::TranslocateConfirm {
                    caster,
                    spell_id: spell_id as u16,
                },
            });
            Ok(())
        },
    );
    // CanEnterZone(zone_short_name[, instance_version]): "" is this zone, -1 this zone's version
    m.add_method(
        "CanEnterZone",
        |_, e, (name, version): (String, Option<i32>)| {
            client_only(e, "CanEnterZone")?;
            let zone_id = if name.is_empty() {
                -1.0
            } else {
                f64::from(e.host.zone_id_by_name(&name))
            };
            let a = [zone_id, f64::from(version.unwrap_or(-1))];
            Ok(e.host
                .mob_get(e.r.id, "CanEnterZone", a)
                .is_some_and(|v| v != 0.0))
        },
    );
    m.add_method("UpdateGroupAAs", |_, e, (points, kind): (i32, u32)| {
        client_only(e, "UpdateGroupAAs")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::UpdateGroupAas { points, kind },
        });
        Ok(())
    });
    for name in ["DialogueWindow", "DiaWind"] {
        m.add_method(name, move |_, e, markdown: String| {
            client_only(e, name)?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::DialogueWindow(markdown),
            });
            Ok(())
        });
    }
    // SendGMCommand(message[, ignore_status]): Client::SendGMCommand, true when command_dispatch runs
    // it. The command itself runs after the script's call returns. shortcut: before the zone has
    // loaded its commands (the first command of the zone) the answer is true.
    m.add_method(
        "SendGMCommand",
        |_, e, (message, ignore): (String, Option<bool>)| {
            client_only(e, "SendGMCommand")?;
            let ignore_status = ignore.unwrap_or(false);
            let code = e
                .host
                .gm_command_check(e.r.id, &message, ignore_status)
                .unwrap_or(0);
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::GmCommand {
                    message,
                    ignore_status,
                },
            });
            Ok(code >= 0)
        },
    );
    // Fling(x, y, z[, ignore_los[, clip_through_walls]]): the speed is worked out; Fling(value, x, y, z[,
    // ignore_los[, clip_through_walls]]): `value` is the speed
    m.add_method("Fling", |_, e, a: Variadic<Value>| fling_call(e, a));
    m.add_method("ShowZoneShardMenu", |_, e, ()| {
        client_only(e, "ShowZoneShardMenu")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ShowZoneShardMenu,
        });
        Ok(())
    });
    // SendItemScale(inst): Client::SendItemScale, an instance of this client's inventory is scaled again and
    // sent (GetSlotByItemInst: another instance is not found, as in GetSlotByItemInst above)
    m.add_method("SendItemScale", |_, e, inst: AnyUserData| {
        client_only(e, "SendItemScale")?;
        let it = inst.borrow::<ItemInst>()?;
        if let (Some(_), Some((client, slot, bag))) = (it.info.as_ref(), it.origin)
            && client == e.r.id
        {
            e.host.act(HostAction::ItemSet {
                client,
                slot: i32::from(slot),
                bag: bag.map_or(-1, i32::from),
                key: "SendItemScale",
                num: 0,
                text: String::new(),
            });
        }
        Ok(())
    });
    m.add_method("UseAugmentContainer", |_, e, slot: i32| {
        client_only(e, "UseAugmentContainer")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::UseAugmentContainer(slot),
        });
        Ok(())
    });
    m.add_method("LockSharedTask", |_, e, lock: bool| {
        client_only(e, "LockSharedTask")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SharedTaskLockEnd {
                end: false,
                flag: lock,
            },
        });
        Ok(())
    });
    m.add_method("EndSharedTask", |_, e, send_fail: Option<bool>| {
        client_only(e, "EndSharedTask")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SharedTaskLockEnd {
                end: true,
                flag: send_fail.unwrap_or(false),
            },
        });
        Ok(())
    });
    // ReloadDataBuckets(): Mob::LoadDataBucketsCache. The port keeps no bucket cache (data_bucket.rs reads
    // the table each time), so there is nothing to reload: true for a client with a character
    m.add_method("ReloadDataBuckets", |_, e, ()| {
        client_only(e, "ReloadDataBuckets")?;
        Ok(info(e).is_some_and(|i| i.character_id != 0))
    });
    m.add_method(
        "SetEXP",
        |_, e, (exp, aa_exp, resexp): (u64, u64, Option<bool>)| {
            client_only(e, "SetEXP")?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetExp {
                    exp,
                    aa_exp,
                    resexp: resexp.unwrap_or(false),
                },
            });
            Ok(())
        },
    );
    m.add_method("ResetTrade", |_, e, ()| {
        client_only(e, "ResetTrade")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ResetTrade,
        });
        Ok(())
    });
    m.add_method("SetGM", |_, e, on: bool| {
        if e.r.kind == EntKind::Client {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetGm(on),
            });
        }
        Ok(())
    });
    // Mob::IsInvisible([other]): without a mob it is false (the C++ default argument)
    m.add_method("IsInvisible", |_, e, other: Option<mlua::AnyUserData>| {
        let other = other
            .and_then(|o| o.borrow::<Ent>().ok().map(|o| o.r))
            .filter(|o| o.kind != EntKind::Null);
        Ok(match other {
            Some(o) if e.r.kind != EntKind::Null => e.host.is_invisible_to(e.r.id, o.id),
            _ => false,
        })
    });
    m.add_method("SetWaypointPause", |_, e, ()| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetWaypointPause,
            });
        }
        Ok(())
    });
    m.add_method("SetNPCAggro", |_, e, on: bool| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetNpcAggro(on),
            });
        }
        Ok(())
    });
    m.add_method(
        "SendAppearanceEffect",
        |_, e, (p1, p2, p3, p4, p5, to): (u32, u32, u32, u32, u32, Option<mlua::AnyUserData>)| {
            if e.r.kind != EntKind::Null {
                // a target that is not a client sends nothing (the C++ checks IsClient)
                let to = match to {
                    None => None,
                    Some(u) => match u.borrow::<Ent>().map(|o| o.r) {
                        Ok(r) if r.kind == EntKind::Client => Some(r.id),
                        _ => return Ok(()),
                    },
                };
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::AppearanceEffect {
                        parms: [p1, p2, p3, p4, p5],
                        to,
                    },
                });
            }
            Ok(())
        },
    );
    m.add_method(
        "FilteredMessage",
        |_, e, (sender, typ, filter, text): (Option<AnyUserData>, u32, i32, String)| {
            client_only(e, "FilteredMessage")?;
            let sender = sender
                .and_then(|o| o.borrow::<Ent>().ok().map(|s| s.r.id))
                .unwrap_or(0);
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::FilteredMessage {
                    sender,
                    typ,
                    filter,
                    text,
                },
            });
            Ok(())
        },
    );
    m.add_method("SendWebLink", |_, e, site: String| {
        if e.r.kind == EntKind::Client && !site.is_empty() {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::WebLink(site),
            });
        }
        Ok(())
    });
    m.add_method("SetFlyMode", |_, e, mode: i32| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetFlyMode(mode.clamp(0, 5) as i8),
            });
        }
        Ok(())
    });
    m.add_method("IsResumedFromZoneSuspend", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.resumed_from_suspend))
    });
    // Mob::SetOOCRegen(percent): the NPC's out-of-combat regen, in place of NPC:OOCRegen
    m.add_method("SetOOCRegen", |_, e, percent: f64| {
        e.host.act(crate::host::HostAction::MobOp {
            id: e.r.id,
            op: crate::MobOp::Set {
                key: "SetOOCRegen",
                args: [percent, 0.0, 0.0, 0.0],
            },
        });
        Ok(())
    });
    // Mob::SetPseudoRoot(on): the mob stands its ground (no walk or run speed) until it is turned off
    m.add_method("SetPseudoRoot", |_, e, on: bool| {
        e.host.act(crate::host::HostAction::MobOp {
            id: e.r.id,
            op: crate::MobOp::Set {
                key: "SetPseudoRoot",
                args: [f64::from(u8::from(on)), 0.0, 0.0, 0.0],
            },
        });
        Ok(())
    });
    // GetMinDMG() / GetMaxDMG(): an NPC's damage range
    m.add_method("GetMinDMG", |_, e, ()| {
        Ok(info(e).map_or(0u32, |i| npc_stat(&i, "min_hit") as u32))
    });
    m.add_method("GetMaxDMG", |_, e, ()| {
        Ok(info(e).map_or(0u32, |i| npc_stat(&i, "max_hit") as u32))
    });
    m.add_method("IsCasting", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.casting))
    });
    read!("GetAppearance", 0u8, |i| i.appearance);
    // NPC::GetNPCStat: the stat by lower-case name
    m.add_method("GetNPCStat", |_, e, name: String| {
        Ok(info(e).map_or(0.0f32, |i| {
            let n = name.to_lowercase();
            i.npc_stats
                .iter()
                .find(|(k, _)| *k == n)
                .map_or(0.0, |(_, v)| *v)
        }))
    });
    m.add_method("SendSound", |_, e, ()| {
        client_only(e, "SendSound")?;
        e.host.act(HostAction::SendSound { client: e.r.id });
        Ok(())
    });
    m.add_method("ProcessSpecialAbilities", |_, e, s: String| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::ProcessSpecialAbilities(s),
            });
        }
        Ok(())
    });
    m.add_method("ChangeRace", |_, e, race: u16| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ChangeRace(race),
        });
        Ok(())
    });
    m.add_method("ChangeGender", |_, e, gender: u8| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ChangeGender(gender),
        });
        Ok(())
    });
    m.add_method("BuffFadeBySpellID", |_, e, spell: u32| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::BuffFadeBySpell(spell),
        });
        Ok(())
    });
    // GetBaseGender: Mob::base_gender, which an illusion (ChangeGender, SetGender) does not change
    m.add_method("GetBaseGender", |_, e, ()| {
        Ok(info(e).map_or(0, |i| i.base_gender))
    });
    m.add_method("GetLastName", |_, e, ()| {
        Ok(info(e).map(|i| i.lastname.clone()).unwrap_or_default())
    });
    m.add_method("IsOnHatelist", |_, e, o: Option<AnyUserData>| {
        let t = o.and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r.id));
        Ok(t.is_some_and(|t| info(e).is_some_and(|i| i.hate_list.contains(&t))))
    });
    m.add_method("GetOwnerID", |_, e, ()| Ok(info(e).map_or(0, |i| i.owner)));
    m.add_method("SetRace", |_, e, race: u16| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetRace(race),
        });
        Ok(())
    });
    m.add_method("SetTexture", |_, e, texture: u8| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetTexture(texture),
        });
        Ok(())
    });
    m.add_method("GetHateListCount", |_, e, ()| {
        Ok(info(e).map_or(0, |i| i.hate_list.len() as u32))
    });
    m.add_method("AssignWaypoints", |_, e, grid: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AssignWaypoints(grid),
            });
        }
        Ok(())
    });
    m.add_method("StopWandering", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::StopWandering,
            });
        }
        Ok(())
    });
    m.add_method("SetTargetable", |_, e, on: bool| {
        if matches!(e.r.kind, EntKind::Npc | EntKind::Client) {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetTargetable(on),
            });
        }
        Ok(())
    });
    // GetPlayerClassBit(class)
    m.add_method("GetClassBitmask", |_, e, ()| {
        Ok(info(e).map_or(0u32, |i| {
            if (1..=16).contains(&i.class) {
                1u32 << (i.class - 1)
            } else {
                0
            }
        }))
    });
    // DropItem(slot): Client::DropItem(slot) (recurse = true): the item becomes a ground object at the client's feet
    m.add_method("DropItem", |_, e, slot: i32| {
        client_only(e, "DropItem")?;
        e.host.act(HostAction::DropItem {
            client: e.r.id,
            slot: slot as i16,
        });
        Ok(())
    });
    // DecreaseByID(item_id, quantity): true when the possessions hold that many (Client::DecreaseByID); the count is
    // the client's own (the bank counts here, the deletion leaves the bank alone, as the C++ does)
    m.add_method("DecreaseByID", |_, e, (item_id, quantity): (u32, i32)| {
        client_only(e, "DecreaseByID")?;
        let have = e.host.client_count_item(e.r.id, item_id);
        if i64::from(have) < i64::from(quantity) {
            return Ok(false);
        }
        e.host.act(HostAction::DecreaseByID {
            client: e.r.id,
            item_id,
            quantity: quantity as i16,
        });
        Ok(true)
    });
    // PutItemInInventory(slot, inst): the instance's item goes into the slot
    m.add_method(
        "PutItemInInventory",
        |_, e, (slot, inst): (i32, mlua::AnyUserData)| {
            client_only(e, "PutItemInInventory")?;
            let Ok(i) = inst.borrow::<ItemInst>() else {
                return Ok(false);
            };
            let Some((item_id, charges, augments, attuned, data)) = i.parts() else {
                return Ok(false);
            };
            e.host.act(HostAction::PutItemInInventory {
                client: e.r.id,
                slot: slot as i16,
                item_id,
                charges,
                augments,
                attuned,
                data,
            });
            Ok(true)
        },
    );
    // DeleteItemInInventory(slot[, quantity[, update_client]])
    m.add_method(
        "DeleteItemInInventory",
        |_, e, (slot, quantity, update): (i32, Option<i32>, Option<bool>)| {
            client_only(e, "DeleteItemInInventory")?;
            e.host.act(HostAction::DeleteItem {
                client: e.r.id,
                slot,
                quantity: quantity.unwrap_or(0),
                update_client: update.unwrap_or(false),
            });
            Ok(())
        },
    );
    m.add_method("Signal", |_, e, signal: i32| signal_call(e, signal));
    m.add_method("CalculateHeadingToTarget", |_, e, (x, y): (f32, f32)| {
        Ok(info(e).map_or(0.0, |i| {
            e.host.heading_angle([i.pos[0], i.pos[1]], [x, y]) as f64
        }))
    });
    // Mob::FindBuff
    // FindBuff(spell_id[, caster_id])
    m.add_method("FindBuff", |_, e, (spell, caster): (u16, Option<u16>)| {
        Ok(info(e).is_some_and(|i| {
            i.buffs
                .iter()
                .any(|b| b.0 == spell && caster.is_none_or(|c| b.1 == c))
        }))
    });
    m.add_method("BuffFadeAll", |_, e, ()| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::BuffFadeAll,
            });
        }
        Ok(())
    });
    // CameraEffect(duration, intensity[, client[, global]])
    m.add_method(
        "CameraEffect",
        |_, e, (duration, intensity, c, _global): (u32, f32, Option<AnyUserData>, Option<bool>)| {
            let client = c
                .and_then(|c| c.borrow::<Ent>().ok().map(|c| c.r))
                .filter(|r| r.kind == EntKind::Client)
                .map(|r| r.id);
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::CameraEffect {
                    client,
                    duration,
                    intensity,
                });
            }
            Ok(())
        },
    );
    m.add_method("SetGrid", |_, e, grid: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetGrid(grid),
            });
        }
        Ok(())
    });
    // `Corpse::Death` does nothing
    m.add_method("Kill", |_, e, ()| {
        if matches!(e.r.kind, EntKind::Npc | EntKind::Client) {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::Kill,
            });
        }
        Ok(())
    });
    m.add_method("SetFollowID", |_, e, id: u32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetFollowId(id),
            });
        }
        Ok(())
    });
    m.add_method("StopNavigation", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::StopNavigation,
            });
        }
        Ok(())
    });
    m.add_method("SetGender", |_, e, gender: u8| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetGender(gender),
        });
        Ok(())
    });
    m.add_method("SetEndurance", |_, e, endurance: i64| {
        client_only(e, "SetEndurance")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetEndurance(endurance),
        });
        Ok(())
    });
    m.add_method("SetBaseGender", |_, e, gender: u8| {
        client_only(e, "SetBaseGender")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetBaseGender(gender),
        });
        Ok(())
    });
    m.add_method("PlayMP3", |_, e, file: String| {
        client_only(e, "PlayMP3")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::PlayMp3(file),
        });
        Ok(())
    });
    m.add_method("SendColoredText", |_, e, (color, msg): (u32, String)| {
        client_only(e, "SendColoredText")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ColoredText { color, msg },
        });
        Ok(())
    });
    m.add_method("Disconnect", |_, e, ()| {
        client_only(e, "Disconnect")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::Disconnect,
        });
        Ok(())
    });
    m.add_method("ChangeTexture", |_, e, texture: u8| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ChangeTexture(texture),
        });
        Ok(())
    });
    m.add_method(
        "HasExpeditionLockout",
        |_, e, (expedition, event): (String, String)| {
            client_only(e, "HasExpeditionLockout")?;
            let cid = info(e).map_or(0, |i| i.character_id);
            Ok(e.host
                .data_call(DataCall::HasDzLockout {
                    char_id: cid,
                    expedition,
                    event,
                })
                .as_deref()
                == Some("1"))
        },
    );
    m.add_method("SetCurrentWP", |_, e, wp: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetCurrentWP(wp),
            });
        }
        Ok(())
    });
    m.add_method("ResumeWandering", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::ResumeWandering,
            });
        }
        Ok(())
    });
    for (name, run) in [
        ("NavigateTo", None),
        ("RunTo", Some(true)),
        ("WalkTo", Some(false)),
    ] {
        m.add_method(name, move |_, e, (x, y, z): (f32, f32, f32)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::NavigateTo { x, y, z, run },
                });
            }
            Ok(())
        });
    }
    m.add_method("PauseWandering", |_, e, seconds: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::PauseWandering(seconds),
            });
        }
        Ok(())
    });
    // AI_SetRoambox(distance, max_x, min_x, max_y, min_y[, delay, min_delay])
    m.add_method(
        "AI_SetRoambox",
        |_, e, a: (f32, f32, f32, f32, f32, Option<u32>, Option<u32>)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::SetRoambox {
                        distance: a.0,
                        max_x: a.1,
                        min_x: a.2,
                        max_y: a.3,
                        min_y: a.4,
                        delay: a.5.unwrap_or(2500),
                        min_delay: a.6.unwrap_or(1000),
                    },
                });
            }
            Ok(())
        },
    );
    // the Inventory reads of a client (`Client::GetInv`) and of a bot (`Bot::GetInv`): `bot_api` registers them too
    m.add_method("CountItemEquippedByID", |_, e, id: u32| {
        count_item_equipped(e, id)
    });
    m.add_method("CountAugmentEquippedByID", |_, e, id: u32| {
        count_augment_equipped(e, id)
    });
    m.add_method("HasAugmentEquippedByID", |_, e, id: u32| {
        has_augment_equipped(e, id)
    });
    m.add_method("HasItemEquippedByID", |_, e, item: u32| {
        has_item_equipped(e, item)
    });
    m.add_method("GetItemIDAt", |_, e, slot: i32| item_id_at(e, slot));
    m.add_method("GetAugmentIDAt", |_, e, (slot, aug): (i32, usize)| {
        augment_id_at(e, slot, aug)
    });
    m.add_method("GetAugmentIDsBySlotID", |lua, e, slot: i32| {
        augment_ids_by_slot(lua, e, slot)
    });
    // HasSkill(skill): Client::HasSkill = GetSkill(skill) > 0 && CanHaveSkill(skill) (a skill cap
    // above 0 for the class at Character:MaxLevel)
    m.add_method("HasSkill", |_, e, skill: u32| {
        client_only(e, "HasSkill")?;
        let have = info(e)
            .and_then(|i| i.skills.get(skill as usize).copied())
            .unwrap_or(0)
            > 0;
        Ok(have && e.host.client_can_have_skill(e.r.id, skill))
    });
    for name in ["GetSkill", "GetRawSkill"] {
        m.add_method(name, move |_, e, skill: usize| {
            client_only(e, name)?;
            Ok(info(e)
                .and_then(|i| i.skills.get(skill).copied())
                .unwrap_or(0))
        });
    }
    m.add_method("GetLanguageSkill", |_, e, lang: usize| {
        client_only(e, "GetLanguageSkill")?;
        Ok(info(e)
            .and_then(|i| i.languages.get(lang).copied())
            .unwrap_or(0))
    });
    m.add_method("IsGrouped", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.group_id != 0))
    });
    // EQ::versions::ClientVersion::RoF2 is 7 (Unknown, Client62, Titanium, SoF, SoD, UF, RoF, RoF2: the
    // `ClientVersion` table of the same name) and its ClientVersionBit 1 << 6
    m.add_method("GetClientVersion", |_, e, ()| {
        client_only(e, "GetClientVersion")?;
        Ok(7u32)
    });
    m.add_method("GetClientVersionBit", |_, e, ()| {
        client_only(e, "GetClientVersionBit")?;
        Ok(64u32)
    });
    m.add_method("HasZoneFlag", |_, e, zone: u32| {
        client_only(e, "HasZoneFlag")?;
        Ok(info(e).is_some_and(|i| i.zone_flags.contains(&zone)))
    });
    for (name, set) in [("SetZoneFlag", true), ("ClearZoneFlag", false)] {
        m.add_method(name, move |_, e, zone: u32| {
            client_only(e, name)?;
            e.host.act(HostAction::ZoneFlag {
                client: e.r.id,
                zone,
                set,
            });
            Ok(())
        });
    }
    m.add_method("AddAAPoints", |_, e, points: u32| {
        client_only(e, "AddAAPoints")?;
        e.host.act(HostAction::AddAaPoints {
            client: e.r.id,
            points,
        });
        Ok(())
    });
    m.add_method("NotifyNewTitlesAvailable", |_, e, ()| {
        client_only(e, "NotifyNewTitlesAvailable")?;
        e.host.act(HostAction::NotifyNewTitles { client: e.r.id });
        Ok(())
    });
    m.add_method("KeyRingCheck", |_, e, item: u32| {
        client_only(e, "KeyRingCheck")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::KeyRingCheck {
                char_id: cid,
                item_id: item,
            })
            .as_deref()
            == Some("1"))
    });
    // The spell book and the gems (IsValidSpell: shortcut, not 0, not 0xFFFFFFFF and below 65536)
    // Client::MemmedCount: the gems that hold a valid spell
    m.add_method("MemmedCount", |_, e, ()| {
        client_only(e, "MemmedCount")?;
        Ok(e.host
            .client_spells(e.r.id)
            .mem
            .iter()
            .filter(|&&s| valid_spell(s))
            .count())
    });
    m.add_method("GetMemmedSpells", |lua, e, ()| {
        client_only(e, "GetMemmedSpells")?;
        let t = lua.create_table()?;
        for s in e
            .host
            .client_spells(e.r.id)
            .mem
            .into_iter()
            .filter(|&s| valid_spell(s))
        {
            t.push(s)?;
        }
        Ok(t)
    });
    // Client::FindSpellBookSlotBySpellID
    m.add_method("FindSpellBookSlotBySpellID", |_, e, spell: u32| {
        client_only(e, "FindSpellBookSlotBySpellID")?;
        Ok(e.host
            .client_spells(e.r.id)
            .book
            .iter()
            .position(|&s| s == spell)
            .map_or(-1, |p| p as i32))
    });
    m.add_method("HasSpellScribed", |_, e, spell: u32| {
        client_only(e, "HasSpellScribed")?;
        Ok(e.host.client_spells(e.r.id).book.contains(&spell))
    });
    m.add_method(
        "GetNextAvailableSpellBookSlot",
        |_, e, start: Option<usize>| {
            client_only(e, "GetNextAvailableSpellBookSlot")?;
            Ok(e.host
                .client_spells(e.r.id)
                .book
                .iter()
                .enumerate()
                .skip(start.unwrap_or(0))
                .find(|(_, s)| !valid_spell(**s))
                .map_or(-1, |(i, _)| i as i32))
        },
    );
    // Client::HasDisciplineLearned
    m.add_method("HasDisciplineLearned", |_, e, spell: u32| {
        client_only(e, "HasDisciplineLearned")?;
        Ok(spell != 0 && e.host.client_spells(e.r.id).disciplines.contains(&spell))
    });
    m.add_method(
        "AddExpeditionLockout",
        |_, e, (expedition, event, seconds, uuid): (String, String, u32, Option<String>)| {
            client_only(e, "AddExpeditionLockout")?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AddDzLockout {
                    expedition,
                    event,
                    seconds,
                    uuid: uuid.unwrap_or_default(),
                },
            });
            Ok(())
        },
    );
    m.add_method("CanHaveSkill", |_, e, skill: u32| {
        client_only(e, "CanHaveSkill")?;
        Ok(e.host.client_can_have_skill(e.r.id, skill))
    });
    // GetDeityName: Deity::GetName of the mob's deity
    m.add_method("GetDeityName", |_, e, ()| {
        Ok(match info(e).map_or(0, |i| i.deity) {
            140 | 396 => "Agnostic",
            201 => "Bertoxxulous",
            202 => "Brell Serilis",
            203 => "Cazic-Thule",
            204 => "Erollisi Marr",
            205 => "Bristlebane",
            206 => "Innoruuk",
            207 => "Karana",
            208 => "Mithaniel Marr",
            209 => "Prexus",
            210 => "Quellious",
            211 => "Rallos Zek",
            212 => "Rodcet Nife",
            213 => "Solusek Ro",
            214 => "The Tribunal",
            215 => "Tunare",
            216 => "Veeshan",
            _ => "UNKNOWN DEITY",
        })
    });
    m.add_method("MaxSkill", |_, e, skill: u32| {
        client_only(e, "MaxSkill")?;
        Ok(e.host.client_max_skill(e.r.id, skill))
    });
    m.add_method("GuildID", |_, e, ()| {
        client_only(e, "GuildID")?;
        Ok(info(e).map_or(0, |i| i.guild_id))
    });
    m.add_method(
        "CashReward",
        |lua, e, (copper, silver, gold, platinum): (u32, u32, u32, u32)| {
            client_only(e, "CashReward")?;
            crate::handin::note_money(lua, e.r.id, copper, silver, gold, platinum);
            e.host.act(HostAction::CashReward {
                client: e.r.id,
                copper,
                silver,
                gold,
                platinum,
            });
            Ok(())
        },
    );
    m.add_method("Save", |_, e, _commit: Option<i32>| {
        client_only(e, "Save")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ClientSave,
        });
        Ok(())
    });
    // NukeItem(item_id[, where]): where is a bit set (worn 1, personal 2, bank 4, ..., cursor 32), 0xFF = all
    m.add_method("NukeItem", |_, e, (item_id, wh): (u32, Option<u8>)| {
        client_only(e, "NukeItem")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::NukeItem {
                item_id,
                wh: wh.unwrap_or(0xFF),
            },
        });
        Ok(())
    });
    m.add_method("GetAlternateCurrencyValue", |_, e, currency: u32| {
        client_only(e, "GetAlternateCurrencyValue")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::AltCurrencyValue {
                char_id: cid,
                currency_id: currency,
            })
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0))
    });
    m.add_method(
        "AddAlternateCurrencyValue",
        |_, e, (c, amount): (u32, i64)| {
            client_only(e, "AddAlternateCurrencyValue")?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AltCurrencyAdd {
                    currency: c,
                    amount,
                },
            });
            Ok(())
        },
    );
    m.add_method(
        "SetAlternateCurrencyValue",
        |_, e, (c, value): (u32, u32)| {
            client_only(e, "SetAlternateCurrencyValue")?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AltCurrencySet { currency: c, value },
            });
            Ok(())
        },
    );
    // RemoveAlternateCurrencyValue(currency, amount): true when the balance covered it
    m.add_method(
        "RemoveAlternateCurrencyValue",
        |_, e, (c, amount): (u32, u32)| {
            client_only(e, "RemoveAlternateCurrencyValue")?;
            let cid = info(e).map_or(0, |i| i.character_id);
            let have = e
                .host
                .data_call(DataCall::AltCurrencyValue {
                    char_id: cid,
                    currency_id: c,
                })
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            if have < amount {
                return Ok(false);
            }
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AltCurrencyAdd {
                    currency: c,
                    amount: -i64::from(amount),
                },
            });
            Ok(true)
        },
    );
    m.add_method("SetBaseRace", |_, e, race: u16| {
        client_only(e, "SetBaseRace")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetBaseRace(race),
        });
        Ok(())
    });
    m.add_method("SetDeity", |_, e, deity: u32| {
        client_only(e, "SetDeity")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetDeity(deity),
        });
        Ok(())
    });
    // HasClassID(class): the class, or a class of the fork's class mask
    m.add_method("HasClassID", |_, e, class: u32| {
        client_only(e, "HasClassID")?;
        Ok(info(e).is_some_and(|i| {
            if i.class_mask == 0 {
                u32::from(i.class) == class
            } else {
                class < 32 && i.class_mask & (1u32 << class) != 0
            }
        }))
    });
    m.add_method("LearnRecipe", |_, e, recipe: u32| {
        client_only(e, "LearnRecipe")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        if let Some(name) = e.host.data_call(DataCall::LearnRecipe {
            char_id: cid,
            recipe_id: recipe,
        }) {
            // MessageString(Chat::LightBlue, TRADESKILL_LEARN_RECIPE, name)
            e.host
                .mob_message(e.r.id, 4, &format!("You have learned the recipe {name}!"));
        }
        Ok(())
    });
    m.add_method("GetRecipeMadeCount", |_, e, id: u32| {
        client_only(e, "GetRecipeMadeCount")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(crate::recipe_api::char_recipe(
            &*e.host,
            "recipe_made",
            cid,
            id,
        ))
    });
    m.add_method("HasRecipeLearned", |_, e, id: u32| {
        client_only(e, "HasRecipeLearned")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(crate::recipe_api::char_recipe(&*e.host, "recipe_learned", cid, id) != 0)
    });
    // the account's flags, age and auto login character name (`account_flags`, `account`)
    fn acct(e: &Ent, what: &'static str, name: String) -> Option<String> {
        e.host.data_call(DataCall::NameLookup {
            what,
            id: info(e).map_or(0, |i| i.account_id),
            name,
        })
    }
    m.add_method("GetAccountFlag", |_, e, flag: String| {
        client_only(e, "GetAccountFlag")?;
        Ok(acct(e, "acct_flag_get", flag).unwrap_or_default())
    });
    m.add_method("GetAccountFlags", |lua, e, ()| {
        client_only(e, "GetAccountFlags")?;
        let v = acct(e, "acct_flags", String::new()).unwrap_or_default();
        lua.create_sequence_from(
            v.split('\u{1f}')
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        )
    });
    m.add_method("SetAccountFlag", |_, e, (flag, value): (String, String)| {
        client_only(e, "SetAccountFlag")?;
        acct(e, "acct_flag_set", format!("{flag}\u{1f}{value}"));
        Ok(())
    });
    m.add_method("ClearAccountFlag", |_, e, flag: String| {
        client_only(e, "ClearAccountFlag")?;
        acct(e, "acct_flag_clear", flag);
        Ok(())
    });
    m.add_method("GetAccountAge", |_, e, ()| {
        client_only(e, "GetAccountAge")?;
        Ok(acct(e, "acct_age", String::new())
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0) as i32)
    });
    m.add_method("GetAutoLoginCharacterName", |_, e, ()| {
        client_only(e, "GetAutoLoginCharacterName")?;
        Ok(acct(e, "acct_auto_login_get", String::new()).unwrap_or_default())
    });
    // SetAutoLoginCharacterName([name]): this character's clean name by default
    m.add_method("SetAutoLoginCharacterName", |_, e, name: Option<String>| {
        client_only(e, "SetAutoLoginCharacterName")?;
        let name = name.unwrap_or_else(|| info(e).map_or(String::new(), |i| clean_name(&i.name)));
        Ok(acct(e, "acct_auto_login_set", name).as_deref() == Some("1"))
    });
    // the PEQ zone flags (`character_peqzone_flags`): the database is the state
    fn peq(e: &Ent, what: &'static str, zone: u32) -> Option<String> {
        e.host.data_call(DataCall::NameLookup {
            what,
            id: info(e).map_or(0, |i| i.character_id),
            name: zone.to_string(),
        })
    }
    m.add_method("HasPEQZoneFlag", |_, e, zone: u32| {
        client_only(e, "HasPEQZoneFlag")?;
        Ok(peq(e, "peq_flag_has", zone).as_deref() == Some("1"))
    });
    m.add_method("GetPEQZoneFlags", |lua, e, ()| {
        client_only(e, "GetPEQZoneFlags")?;
        let v = peq(e, "peq_flags", 0).unwrap_or_default();
        lua.create_sequence_from(v.split(',').filter_map(|s| s.parse::<u32>().ok()))
    });
    m.add_method("SetPEQZoneFlag", |_, e, zone: u32| {
        client_only(e, "SetPEQZoneFlag")?;
        peq(e, "peq_flag_set", zone);
        Ok(())
    });
    m.add_method("ClearPEQZoneFlag", |_, e, zone: u32| {
        client_only(e, "ClearPEQZoneFlag")?;
        peq(e, "peq_flag_clear", zone);
        Ok(())
    });
    // SendZoneFlagInfo(to) / SendPEQZoneFlagInfo(to): the flags of this client, told to `to`
    for name in ["SendZoneFlagInfo", "SendPEQZoneFlagInfo"] {
        m.add_method(name, move |_, e, to: AnyUserData| {
            client_only(e, name)?;
            let Ok(to) = to.borrow::<Ent>() else {
                return Ok(());
            };
            if to.r.kind == EntKind::Client {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::Set {
                        key: name,
                        args: [f64::from(to.r.id), 0.0, 0.0, 0.0],
                    },
                });
            }
            Ok(())
        });
    }
    // the zone reads the flags from the database each time: nothing to reload
    m.add_method("LoadPEQZoneFlags", |_, e, ()| {
        client_only(e, "LoadPEQZoneFlags")
    });
    // RemoveAAPoints(points): false when the client has fewer
    m.add_method("RemoveAAPoints", |_, e, points: u32| {
        client_only(e, "RemoveAAPoints")?;
        let have = e
            .host
            .mob_get(e.r.id, "GetAAPoints", [0.0; 2])
            .unwrap_or(0.0) as u32;
        if have < points {
            return Ok(false);
        }
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::Set {
                key: "RemoveAAPoints",
                args: [f64::from(points), 0.0, 0.0, 0.0],
            },
        });
        Ok(true)
    });
    // TakePlatinum(platinum[, update_client]): false when the client carries less
    m.add_method(
        "TakePlatinum",
        |_, e, (platinum, update): (u32, Option<bool>)| {
            client_only(e, "TakePlatinum")?;
            // the host checks the purse against the copper of the platinum, counting what this event queued
            Ok(e.host.client_take_money(
                e.r.id,
                u64::from(platinum) * 1000,
                update.unwrap_or(false),
            ))
        },
    );
    // ScribeSpells(min_level, max_level): Client::ScribeSpells, the count it scribes: the scribeable spells
    // (gates included) that fit the free spell book slots, read before the scribing runs. The levels are uint8
    m.add_method("ScribeSpells", |_, e, (min, max): (i64, i64)| {
        client_only(e, "ScribeSpells")?;
        let (min, max) = (min as u8, max as u8);
        let packed = f64::from(u32::from(min) * 256 + u32::from(max));
        let n = e
            .host
            .mob_get(e.r.id, "LearnListCount", [packed, 0.0])
            .unwrap_or(0.0) as usize;
        let free = e
            .host
            .client_spells(e.r.id)
            .book
            .iter()
            .filter(|s| !valid_spell(**s))
            .count();
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::Set {
                key: "ScribeSpells",
                args: [f64::from(min), f64::from(max), 0.0, 0.0],
            },
        });
        Ok(n.min(free))
    });
    // GetLearnableDisciplines / GetScribeableSpells([min_level[, max_level]]): the spell ids, ascending
    for (name, kind) in [
        ("GetLearnableDisciplines", 1u32),
        ("GetScribeableSpells", 0),
    ] {
        m.add_method(name, move |lua, e, (min, max): (Option<u8>, Option<u8>)| {
            client_only(e, name)?;
            let packed = f64::from(
                kind * 65536 + u32::from(min.unwrap_or(0)) * 256 + u32::from(max.unwrap_or(0)),
            );
            let n = e
                .host
                .mob_get(e.r.id, "LearnListCount", [packed, 0.0])
                .unwrap_or(0.0) as usize;
            let t = lua.create_table()?;
            for i in 0..n.min(100_000) {
                if let Some(v) = e.host.mob_get(e.r.id, "LearnListAt", [packed, i as f64]) {
                    t.set(i + 1, v as u32)?;
                }
            }
            Ok(t)
        });
    }
    // GetCorpseCount() / GetCorpseID(nth): the character corpse rows (GetCorpseItemAt is not ported)
    m.add_method("GetCorpseCount", |_, e, ()| {
        client_only(e, "GetCorpseCount")?;
        Ok(e.host
            .data_call(DataCall::NameLookup {
                what: "corpse_count",
                id: info(e).map_or(0, |i| i.character_id),
                name: String::new(),
            })
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0))
    });
    // GetCorpseItemAt(corpse_id, slot): Client::GetCorpseItemAt, the item id in that equip slot of the
    // corpse (0 for corpse 0 or an empty slot)
    m.add_method("GetCorpseItemAt", |_, e, (corpse, slot): (i32, i32)| {
        client_only(e, "GetCorpseItemAt")?;
        if corpse == 0 {
            return Ok(0);
        }
        Ok(e.host
            .data_call(DataCall::NameLookup {
                what: "corpse_item_at",
                id: corpse as u32,
                name: (slot as u16).to_string(),
            })
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0))
    });
    m.add_method("GetCorpseID", |_, e, nth: i32| {
        client_only(e, "GetCorpseID")?;
        Ok(e.host
            .data_call(DataCall::NameLookup {
                what: "corpse_nth",
                id: info(e).map_or(0, |i| i.character_id),
                name: nth.to_string(),
            })
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0))
    });
    // Client::KeyRingLoad order: the item ids ascending
    fn key_ring(e: &Ent) -> Vec<u32> {
        let cid = info(e).map_or(0, |i| i.character_id);
        e.host
            .data_call(DataCall::KeyRingList { char_id: cid })
            .unwrap_or_default()
            .split(',')
            .filter_map(|s| s.parse().ok())
            .collect()
    }
    m.add_method("GetKeyRing", |lua, e, ()| {
        client_only(e, "GetKeyRing")?;
        lua.create_sequence_from(key_ring(e))
    });
    m.add_method("KeyRingClear", |_, e, ()| {
        client_only(e, "KeyRingClear")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::KeyRingClear { char_id: cid })
            .is_some())
    });
    m.add_method("KeyRingRemove", |_, e, item: u32| {
        client_only(e, "KeyRingRemove")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::KeyRingRemove {
                char_id: cid,
                item_id: item,
            })
            .is_some())
    });
    // KeyRingList([client]): the keys to the target (default: self), an item that does not exist is skipped
    m.add_method("KeyRingList", |_, e, to: Option<mlua::AnyUserData>| {
        client_only(e, "KeyRingList")?;
        let to = match to {
            Some(u) => match u.borrow::<Ent>() {
                Ok(t) if t.r.kind == EntKind::Client => t.r.id,
                _ => return Ok(()),
            },
            None => e.r.id,
        };
        let mut head = "Keys on Keyring:".to_string();
        if to != e.r.id {
            head = format!(
                "Keys on Keyring for {}:",
                info(e).map_or(String::new(), |i| clean_name(&i.name))
            );
        }
        e.host.mob_message(to, 4, &head);
        let links = e.host.rule("World:UseItemLinksForKeyRing").as_deref() == Some("true");
        for id in key_ring(e) {
            let Some(ItemVal::Str(name)) = e.host.item_field(id, "Name") else {
                continue;
            };
            e.host
                .mob_message(to, 4, &if links { e.host.item_link(id) } else { name });
        }
        Ok(())
    });
    m.add_method("KeyRingAdd", |_, e, item: u32| {
        client_only(e, "KeyRingAdd")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::KeyRingAdd {
                char_id: cid,
                item_id: item,
            })
            .as_deref()
            == Some("1"))
    });
    // AddItem({item_id = , charges = , augment_one = ..., attuned = , slot_id = })
    m.add_method("AddItem", |_, e, args: mlua::MultiValue| add_item(e, args));
    // GetRaid(): a null raid (`valid` false) when the client is in none
    m.add_method("GetRaid", |lua, e, ()| {
        let i = info(e).unwrap_or_default();
        lua.create_userdata(Raid {
            host: e.host.clone(),
            id: i.raid_id,
            members: i.raid_members.clone(),
        })
    });
    // GetLDoNWins / GetLDoNLosses (the five themes summed as uint32) and the *Theme(theme) getters
    // (0 for a theme outside GUK..TAK), read live from the profile
    fn ldon(e: &Ent) -> crate::LdonStats {
        e.host.client_ldon_stats(e.r.id).unwrap_or_default()
    }
    fn theme(v: &[i32; 5], t: i64) -> i64 {
        if (1..=5).contains(&t) {
            i64::from(v[t as usize - 1] as u32 as i32)
        } else {
            0
        }
    }
    fn sum(v: &[i32; 5]) -> i64 {
        i64::from(v.iter().fold(0u32, |a, b| a.wrapping_add(*b as u32)) as i32)
    }
    m.add_method("GetLDoNWins", |_, e, ()| {
        client_only(e, "GetLDoNWins")?;
        Ok(sum(&ldon(e).wins))
    });
    m.add_method("GetLDoNLosses", |_, e, ()| {
        client_only(e, "GetLDoNLosses")?;
        Ok(sum(&ldon(e).losses))
    });
    m.add_method("GetLDoNWinsTheme", |_, e, t: i64| {
        client_only(e, "GetLDoNWinsTheme")?;
        Ok(theme(&ldon(e).wins, t))
    });
    m.add_method("GetLDoNLossesTheme", |_, e, t: i64| {
        client_only(e, "GetLDoNLossesTheme")?;
        Ok(theme(&ldon(e).losses, t))
    });
    m.add_method("GetLDoNPointsTheme", |_, e, t: i64| {
        client_only(e, "GetLDoNPointsTheme")?;
        Ok(theme(&ldon(e).points, t))
    });
    m.add_method("UpdateLDoNPoints", |_, e, (t, points): (u32, i32)| {
        client_only(e, "UpdateLDoNPoints")?;
        e.host.act(HostAction::LdonPoints {
            client: e.r.id,
            theme: t,
            points,
        });
        Ok(())
    });
    // GetInventorySlots(): every slot id of the possessions, bank and shared bank and of their bags
    m.add_method("GetInventorySlots", |lua, e, ()| {
        client_only(e, "GetInventorySlots")?;
        const RANGES: [(i16, i16); 7] = [
            (0, 33),
            (4010, 6009),
            (6010, 6209),
            (2000, 2023),
            (6210, 11009),
            (2500, 2501),
            (11010, 11409),
        ];
        lua.create_sequence_from(RANGES.iter().flat_map(|&(b, e)| b..=e))
    });
    // GetRaidOrGroupOrSelf([clients_only]): the raid's members in this zone, else the group's, else the
    // client itself (clients_only leaves out bots and mercenaries)
    m.add_method(
        "GetRaidOrGroupOrSelf",
        |lua, e, clients_only: Option<bool>| {
            client_only(e, "GetRaidOrGroupOrSelf")?;
            let i = info(e).unwrap_or_default();
            let ids: Vec<u32> = if i.raid_id != 0 {
                i.raid_members.iter().map(|m| m.1).collect()
            } else if i.group_id != 0 {
                i.group_members.clone()
            } else {
                vec![e.r.id]
            };
            let refs = ids
                .into_iter()
                .filter(|&id| id != 0)
                .map(|id| kind_of(&e.host, id))
                .filter(|r| !clients_only.unwrap_or(false) || r.kind == EntKind::Client);
            let t = lua.create_table()?;
            for r in refs {
                t.push(mk(lua, &e.host, r)?)?;
            }
            Ok(t)
        },
    );
    m.add_method("IsRaidGrouped", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.raid_id != 0))
    });
    m.add_method("GetGroup", |lua, e, ()| get_group(lua, e));
    // GetFactionLevel(char_id, npc_id, race, class, deity, faction, npc): Client::GetFactionLevel
    // with the faction values of this client and the race / class / deity given
    m.add_method(
        "GetFactionLevel",
        |_,
         e,
         (char_id, _npc_id, race, class, deity, faction, npc): (
            u32,
            u32,
            u32,
            u32,
            u32,
            i32,
            Value,
        )| {
            client_only(e, "GetFactionLevel")?;
            let npc = match npc {
                Value::UserData(u) => u
                    .borrow::<Ent>()
                    .ok()
                    .filter(|n| n.r.kind != EntKind::Null)
                    .map(|n| n.r.id),
                _ => None,
            };
            Ok(e.host.client_faction_level(
                e.r.id,
                crate::host::FactionArgs {
                    char_id,
                    race,
                    class,
                    deity,
                    faction,
                    npc,
                },
            ))
        },
    );
    // HasItemOnCorpse(item_id): an item (or augment) on any of the character's corpses
    m.add_method("HasItemOnCorpse", |_, e, item_id: u32| {
        client_only(e, "HasItemOnCorpse")?;
        let char_id = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::ItemOnCorpse { char_id, item_id })
            .as_deref()
            == Some("1"))
    });
    // GetIPString(): Client::GetIPString, the address of GetIP (in_addr: the first octet is the low byte)
    m.add_method("GetIPString", |_, e, ()| {
        client_only(e, "GetIPString")?;
        Ok(ip_string(e))
    });
    // GetIPExemption(): Database::GetIPExemption, the `ip_exemptions` amount of the address, else the
    // rule World:MaxClientsPerIP
    m.add_method("GetIPExemption", |_, e, ()| {
        client_only(e, "GetIPExemption")?;
        let row = e.host.data_call(DataCall::IpExemption { ip: ip_string(e) });
        Ok(row.and_then(|v| v.parse::<i32>().ok()).unwrap_or_else(|| {
            e.host
                .rule("World:MaxClientsPerIP")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        }))
    });
    m.add_method("SetIPExemption", |_, e, amount: i32| {
        client_only(e, "SetIPExemption")?;
        e.host.data_call(DataCall::SetIpExemption {
            ip: ip_string(e),
            amount,
        });
        Ok(())
    });
    m.add_method("GetInventory", |lua, e, ()| {
        client_only(e, "GetInventory")?;
        lua.create_userdata(Inventory {
            host: e.host.clone(),
            client: e.r.id,
        })
    });
    // GetBindX/Y/Z/Heading/ZoneID([index]): m_pp.binds[index] (index 0 by default)
    for (name, field) in [
        ("GetBindX", 0usize),
        ("GetBindY", 1),
        ("GetBindZ", 2),
        ("GetBindHeading", 3),
    ] {
        m.add_method(name, move |_, e, index: Option<u32>| {
            client_only(e, name)?;
            Ok(e.host
                .client_bind(e.r.id, index.unwrap_or(0))
                .map_or(0.0, |b| b.1[field]))
        });
    }
    m.add_method("GetBindZoneID", |_, e, index: Option<u32>| {
        client_only(e, "GetBindZoneID")?;
        Ok(e.host
            .client_bind(e.r.id, index.unwrap_or(0))
            .map_or(0, |b| b.0))
    });
    // Popup(title, text[, popup_id[, negative_id[, buttons[, duration[, button0, button1[, sound]]]]]])
    m.add_method("Popup", |_, e, a: Variadic<Value>| {
        client_only(e, "Popup")?;
        let text = |i: usize| match a.get(i) {
            Some(Value::String(s)) => Some(s.to_string_lossy()),
            Some(Value::Integer(n)) => Some(n.to_string()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        };
        let n = |i: usize| a.get(i).map_or(0, |v| num(v) as u32);
        let (Some(title), Some(body)) = (text(0), text(1)) else {
            return Err(mlua::Error::runtime("Popup: no matching overload"));
        };
        e.host.act(HostAction::Popup {
            client: e.r.id,
            title,
            text: body,
            popup_id: n(2),
            negative_id: n(3),
            buttons: n(4),
            duration: n(5),
            button_names: text(6).zip(text(7)),
            sound_controls: n(8),
        });
        Ok(())
    });
    // SendMarqueeMessage / Marquee: (type, message[, duration]) or (type, priority, fade_in,
    // fade_out, duration, message); the short form is priority 510, fade in 0, fade out 3000,
    // duration 3000 by default
    for name in ["SendMarqueeMessage", "Marquee"] {
        m.add_method(name, move |_, e, a: Variadic<Value>| {
            client_only(e, name)?;
            let n = |i: usize| a.get(i).map_or(0, |v| num(v) as u32);
            let s = |i: usize| match a.get(i) {
                Some(Value::String(s)) => s.to_string_lossy(),
                Some(v) => num(v).to_string(),
                None => String::new(),
            };
            let (priority, fade_in, fade_out, duration, text) = if a.len() >= 6 {
                (n(1), n(2), n(3), n(4), s(5))
            } else {
                (510, 0, 3000, if a.len() >= 3 { n(2) } else { 3000 }, s(1))
            };
            e.host.act(HostAction::Marquee {
                client: e.r.id,
                typ: n(0),
                priority,
                fade_in,
                fade_out,
                duration,
                text,
            });
            Ok(())
        });
    }
    // QuestSay(client, text[, {speak_mode, journal_mode, language, message_type}])
    m.add_method(
        "QuestSay",
        |_, e, (client, text, opts): (AnyUserData, String, Option<mlua::Table>)| {
            if e.r.kind != EntKind::Npc {
                return Ok(());
            }
            let Some(c) = client.borrow::<Ent>().ok().map(|c| c.r) else {
                return Ok(());
            };
            if c.kind != EntKind::Client {
                return Ok(());
            }
            let get = |k: &str, d: i32| {
                opts.as_ref()
                    .and_then(|t| t.get::<Option<i32>>(k).ok().flatten())
                    .unwrap_or(d)
            };
            // the rule turns the journal off whatever the script asks (Log2 = 2)
            let journal = if e
                .host
                .rule("NPC:EnableNPCQuestJournal")
                .is_some_and(|v| v == "true" || v == "1")
            {
                get("journal_mode", 2)
            } else {
                0
            };
            // EntityList::QuestJournalledSayClose: the saylinks go in unless the dialogue window shows it
            let window = e
                .host
                .rule("Chat:QuestDialogueUsesDialogueWindow")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let text = if window {
                text
            } else {
                crate::saylink_inject::inject_if(&*e.host, "Chat:AutoInjectSaylinksToSay", text)
            };
            e.host.act(HostAction::QuestSay {
                npc: e.r.id,
                client: c.id,
                text,
                // Journal::SpeakMode::Say, CommonTongue, Chat::NPCQuestSay
                speak_mode: get("speak_mode", 1),
                journal_mode: journal,
                language: get("language", 0),
                msg_type: get("message_type", 10) as u32,
            });
            Ok(())
        },
    );
    // ---- changes ----
    m.add_method(
        "RemoveFromHateList",
        |_, e, o: Option<mlua::AnyUserData>| {
            let target = o.and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r.id));
            if let (EntKind::Npc, Some(target)) = (e.r.kind, target.filter(|&t| t != 0)) {
                e.host.act(HostAction::RemoveFromHateList {
                    npc: e.r.id,
                    target,
                });
            }
            Ok(())
        },
    );
    m.add_method("WipeHateList", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::WipeHateList { npc: e.r.id });
        }
        Ok(())
    });
    // TypesTemporaryPets(type_id[, target[, name[, duration[, follow[, stick]]]]])
    m.add_method("TypesTemporaryPets", |_, e, args: Variadic<Value>| {
        if e.r.kind == EntKind::Null {
            return Ok(());
        }
        let int = |i: usize| match args.get(i) {
            Some(Value::Integer(v)) => *v as u32,
            Some(Value::Number(n)) => *n as u32,
            _ => 0,
        };
        let target = match args.get(1) {
            Some(Value::UserData(o)) => o.borrow::<Ent>().map_or(0, |o| o.r.id),
            _ => 0,
        };
        let name = match args.get(2) {
            Some(Value::String(s)) => s.to_str().map(|s| s.to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        let flag = |i: usize, default: bool| match args.get(i) {
            Some(Value::Boolean(b)) => *b,
            _ => default,
        };
        e.host.act(HostAction::TypesTemporaryPets {
            owner: e.r.id,
            npc_type: int(0),
            target,
            name,
            duration: int(3),
            follow: flag(4, true),
            stick: flag(5, false),
        });
        Ok(())
    });
    m.add_method("AddToHateList", |_, e, args: Variadic<Value>| {
        // AddToHateList(other, hate = 0, damage = 0, yell_for_help = true, ...) (lua_mob.cpp:1057-1080)
        if let (true, Some(Value::UserData(o))) = (e.r.kind == EntKind::Npc, args.first())
            && let Ok(o) = o.borrow::<Ent>()
            && o.r.kind != EntKind::Null
        {
            let num = |i: usize| match args.get(i) {
                Some(Value::Integer(i)) => *i,
                Some(Value::Number(n)) => *n as i64,
                _ => 0,
            };
            e.host.act(HostAction::AddToHateList {
                npc: e.r.id,
                target: o.r.id,
                hate: num(1),
                damage: num(2),
                yell: !matches!(args.get(3), Some(Value::Boolean(false))),
            });
        }
        Ok(())
    });
    // the NPC's loot (NPC::AddLootTable, RemoveItem, ClearLootItems, AddLootCash, RemoveLootCash)
    m.add_method("AddLootTable", |_, e, id: Option<u32>| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::NpcAddLootTable {
                npc: e.r.id,
                table: id,
            });
        }
        Ok(())
    });
    m.add_method(
        "RemoveItem",
        |_, e, (item_id, quantity, slot): (u32, Option<u16>, Option<u16>)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::NpcRemoveItem {
                    npc: e.r.id,
                    item_id,
                    quantity: quantity.unwrap_or(0),
                    slot: slot.unwrap_or(0),
                });
            } else if e.r.kind == EntKind::Client {
                // Client:RemoveItem(item_id[, quantity]): `Client::RemoveItem(item_id, quantity = 1)`
                e.host.act(HostAction::RemoveItem {
                    client: e.r.id,
                    item_id,
                    quantity: u32::from(quantity.unwrap_or(1)),
                });
            }
            Ok(())
        },
    );
    // ClearLootItems, and ClearItemList, its upstream Lua name
    for name in ["ClearLootItems", "ClearItemList"] {
        m.add_method(name, |_, e, ()| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::NpcClearLoot { npc: e.r.id });
            }
            Ok(())
        });
    }
    m.add_method(
        "AddLootCash",
        |_, e, (copper, silver, gold, platinum): (u32, u32, u32, u32)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::NpcLootCash {
                    npc: e.r.id,
                    copper,
                    silver,
                    gold,
                    platinum,
                });
            }
            Ok(())
        },
    );
    m.add_method("RemoveLootCash", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::NpcLootCash {
                npc: e.r.id,
                copper: 0,
                silver: 0,
                gold: 0,
                platinum: 0,
            });
        }
        Ok(())
    });
    m.add_method("Depop", |_, e, start_timer: Option<bool>| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::Depop {
                id: e.r.id,
                start_timer: start_timer.unwrap_or(true),
            });
        }
        Ok(())
    });
    // DoAnim(anim[, speed[, ackreq[, filter]]]): the ack request and the filter are the clients'
    m.add_method(
        "DoAnim",
        |_, e, (anim, speed, _ack, _filter): (i32, Option<i32>, Option<bool>, Option<i32>)| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::DoAnim {
                    id: e.r.id,
                    anim,
                    speed: speed.unwrap_or(0),
                });
            }
            Ok(())
        },
    );
    m.add_method("SetHP", |_, e, hp: i64| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::SetHp { id: e.r.id, hp });
        }
        Ok(())
    });
    m.add_method("SetLevel", |_, e, (level, _command): (u8, Option<bool>)| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::SetLevel { id: e.r.id, level });
        }
        Ok(())
    });
    // NPC:MoveTo(x, y, z, h, save_guard): NPC::MoveTo, the NPC walks there
    m.add_method(
        "MoveTo",
        |_, e, (x, y, z, h, save): (f32, f32, f32, Option<f32>, Option<bool>)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::MoveTo {
                        pos: [x, y, z, h.unwrap_or(0.0)],
                        save_guard: save.unwrap_or(false),
                    },
                });
            }
            Ok(())
        },
    );
    m.add_method(
        "GMMove",
        |_, e, (x, y, z, h, save_guard_spot): (f32, f32, f32, Option<f32>, Option<bool>)| {
            if e.r.kind != EntKind::Null {
                // Mob::GMMove(x, y, z, heading = 0.01, save_guard_spot = true) (mob.h:734)
                let heading = h.unwrap_or(0.01);
                e.host.act(HostAction::Teleport {
                    id: e.r.id,
                    pos: [x, y, z, heading],
                });
                // an NPC that is moved keeps the new place as its guard spot
                if e.r.kind == EntKind::Npc && save_guard_spot.unwrap_or(true) {
                    e.host.act(HostAction::MobOp {
                        id: e.r.id,
                        op: MobOp::SaveGuardSpot {
                            pos: Some([x, y, z, heading]),
                            clear: false,
                        },
                    });
                }
            }
            Ok(())
        },
    );
    // CastSpell(spell_id, target_id[, slot[, cast_time[, mana_cost ...]]]): true when the cast started
    m.add_method(
        "CastSpell",
        |_, e, (spell, target, _slot, cast_time): (u32, Option<u32>, Option<i32>, Option<i32>)| {
            if e.r.kind == EntKind::Null || !e.host.is_valid_spell(spell) {
                return Ok(false);
            }
            e.host.act(HostAction::CastSpell {
                caster: e.r.id,
                target: target.unwrap_or(0),
                spell,
                cast_time: cast_time.unwrap_or(-1),
            });
            Ok(true)
        },
    );
    m.add_method(
        "SetAppearance",
        |_, e, (value, ignore_self): (u32, Option<bool>)| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::SetAppearance {
                    id: e.r.id,
                    value,
                    ignore_self: ignore_self.unwrap_or(true),
                });
            }
            Ok(())
        },
    );
    // SendSpellEffect(effect, duration, finish_delay, zone_wide, unk020[, perm_effect[, client]])
    m.add_method(
        "SendSpellEffect",
        |_,
         e,
         (effect, duration, finish_delay, zone_wide, unk020, perm, client): (
            u32,
            u32,
            u32,
            bool,
            u32,
            Option<bool>,
            Option<AnyUserData>,
        )| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::SendSpellEffect {
                    id: e.r.id,
                    effect,
                    duration,
                    finish_delay,
                    zone_wide,
                    unk020,
                    perm_effect: perm.unwrap_or(false),
                    client: client
                        .and_then(|c| crate::entity_ref(&c))
                        .map_or(0, |r| r.id),
                });
            }
            Ok(())
        },
    );
    m.add_method("SignalNPC", |_, e, signal: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::SignalNpc {
                npc: e.r.id,
                signal,
            });
        }
        Ok(())
    });
    m.add_method(
        "MovePC",
        |_, e, (zone_id, x, y, z, h): (u32, f32, f32, f32, f32)| {
            client_only(e, "MovePC")?;
            e.host.act(HostAction::MovePc {
                client: e.r.id,
                zone_id,
                pos: [x, y, z, h],
            });
            Ok(())
        },
    );
    // SummonBaggedItems(bag_item_id, {{item_id, charges, attuned, augment_one .. augment_six}, ...}):
    // the rows in table order
    m.add_method(
        "SummonBaggedItems",
        |_, e, (bag_id, list): (u32, mlua::Table)| {
            client_only(e, "SummonBaggedItems")?;
            let mut items = Vec::new();
            for row in list.sequence_values::<mlua::Table>() {
                let t = row?;
                let mut augments = [0u32; 6];
                for (i, k) in AUGMENT_KEYS.iter().enumerate() {
                    augments[i] = t.get::<Option<u32>>(*k)?.unwrap_or(0);
                }
                items.push(crate::host::BagItem {
                    item_id: t.get::<Option<u32>>("item_id")?.unwrap_or(0),
                    charges: t.get::<Option<i16>>("charges")?.unwrap_or(0),
                    augments,
                    attuned: t.get::<Option<bool>>("attuned")?.unwrap_or(false),
                });
            }
            e.host.act(HostAction::SummonBaggedItems {
                client: e.r.id,
                bag_id,
                items,
            });
            Ok(())
        },
    );
    // SummonItemIntoInventory({item_id, charges, augment_one .. augment_six, attuned}): SummonItem
    // into the first free slot FindFreeSlot gives (the cursor when the bags are full)
    m.add_method("SummonItemIntoInventory", |lua, e, t: mlua::Table| {
        client_only(e, "SummonItemIntoInventory")?;
        let item_id: u32 = t.get::<Option<u32>>("item_id")?.unwrap_or(0);
        if item_id == 0 {
            return Ok(());
        }
        let charges: i16 = t.get::<Option<i16>>("charges")?.unwrap_or(-1);
        let mut augments = [0u32; 6];
        for (i, k) in AUGMENT_KEYS.iter().enumerate() {
            augments[i] = t.get::<Option<u32>>(*k)?.unwrap_or(0);
        }
        let attuned = t.get::<Option<bool>>("attuned")?.unwrap_or(false);
        e.host.act(HostAction::SummonItemIntoInventory {
            client: e.r.id,
            item_id,
            charges,
            augments,
            attuned,
        });
        crate::handin::note_summoned(lua, e.r.id, item_id);
        Ok(())
    });
    crate::expedition_api::add_client_methods(m);
    crate::move_api::add_methods(m);
    m.add_method(
        "MovePCInstance",
        |_, e, (zone_id, instance_id, x, y, z, h): (u32, u32, f32, f32, f32, f32)| {
            client_only(e, "MovePCInstance")?;
            e.host.act(HostAction::MovePcInstance {
                client: e.r.id,
                zone_id,
                instance_id,
                pos: [x, y, z, h],
            });
            Ok(())
        },
    );
    // SetSkill(skill_id, value): Client::SetSkill drops a skill above HIGHEST_SKILL (77; a negative id
    // indexes before the array in the C++; it is dropped here)
    m.add_method("SetSkill", |_, e, (skill, value): (i32, i32)| {
        client_only(e, "SetSkill")?;
        if (0..=77).contains(&skill) {
            e.host.act(HostAction::SetSkill {
                client: e.r.id,
                skill: skill as u32,
                value: value as u16,
            });
        }
        Ok(())
    });
    m.add_method(
        "AddMoneyToPP",
        |lua, e, (c, s, g, p, update): (u32, u32, u32, u32, Option<bool>)| {
            client_only(e, "AddMoneyToPP")?;
            crate::handin::note_money(lua, e.r.id, c, s, g, p);
            e.host.act(HostAction::AddMoneyToPP {
                client: e.r.id,
                copper: c,
                silver: s,
                gold: g,
                platinum: p,
                update_client: update.unwrap_or(false),
            });
            Ok(())
        },
    );
    m.add_method(
        "TakeMoneyFromPP",
        |_, e, (copper, update): (i64, Option<bool>)| {
            client_only(e, "TakeMoneyFromPP")?;
            Ok(e.host
                .client_take_money(e.r.id, copper as u64, update.unwrap_or(false)))
        },
    );
    m.add_method("GiveCash", |lua, e, (c, s, g, p): (u32, u32, u32, u32)| {
        client_only(e, "GiveCash")?;
        // givecash -> CashReward -> AddMoneyToPP, only for a non-zero amount
        if c | s | g | p != 0 {
            crate::handin::note_money(lua, e.r.id, c, s, g, p);
        }
        e.host.act(HostAction::GiveCash {
            client: e.r.id,
            copper: c,
            silver: s,
            gold: g,
            platinum: p,
        });
        Ok(())
    });
    // QuestReward(npc, copper, silver, gold, platinum, item_id, exp, faction): the call shape of the
    // converted quests (also QuestReward(npc, {table}) in newer scripts)
    // QuestReward(target[, copper, silver, gold, platinum, itemid, exp, faction]) / QuestReward(target, {copper =,
    // silver =, gold =, platinum =, itemid =, items = {..}, exp =, faction = bool or {faction, amount}}):
    // Client::QuestReward. The coin and the items go first (the hand-in keeps a note of the coin); the faction,
    // the experience and the reward window follow (HostAction::QuestReward).
    m.add_method("QuestReward", |lua, e, args: Variadic<Value>| {
        client_only(e, "QuestReward")?;
        let n = |i: usize| match args.get(i) {
            Some(Value::Integer(v)) => *v as u32,
            Some(Value::Number(v)) => *v as u32,
            _ => 0,
        };
        let target = match args.first() {
            Some(Value::UserData(u)) => crate::entity_ref(u).map_or(0, |r| r.id),
            _ => 0,
        };
        let mut items = [-1i32; 8];
        let mut faction = false;
        let mut reward_faction = (0u32, 0i32);
        let (copper, silver, gold, platinum, exp) = if let Some(Value::Table(t)) = args.get(1) {
            let g = |k: &str| t.get::<Option<u32>>(k).ok().flatten().unwrap_or(0);
            if let Some(id) = t.get::<Option<u32>>("itemid").ok().flatten() {
                items[0] = id as i32;
            }
            // an items table replaces itemid (as the C++ does), up to the first nil
            if let Ok(Some(list)) = t.get::<Option<mlua::Table>>("items") {
                for (i, slot) in items.iter_mut().enumerate() {
                    match list.get::<Option<u32>>(i + 1).ok().flatten() {
                        Some(id) => *slot = id as i32,
                        None => break,
                    }
                }
            }
            match t.get::<Value>("faction")? {
                Value::Table(f) => {
                    reward_faction = (
                        f.get::<Option<u32>>(1).ok().flatten().unwrap_or(0),
                        f.get::<Option<i32>>(2).ok().flatten().unwrap_or(0),
                    )
                }
                Value::Boolean(b) => faction = b,
                _ => {}
            }
            (g("copper"), g("silver"), g("gold"), g("platinum"), g("exp"))
        } else {
            // the positional overload's struct is zeroed (memset), the table one starts at -1
            items = [0; 8];
            items[0] = n(5) as i32;
            faction = matches!(args.get(7), Some(Value::Boolean(true)));
            (n(1), n(2), n(3), n(4), n(6))
        };
        if copper | silver | gold | platinum != 0 {
            crate::handin::note_money(lua, e.r.id, copper, silver, gold, platinum);
            // update_client false: the reward window carries the coin, no OP_MoneyUpdate
            e.host.act(HostAction::AddMoneyToPP {
                client: e.r.id,
                copper,
                silver,
                gold,
                platinum,
                update_client: false,
            });
        }
        for &item in items.iter().filter(|&&i| i > 0) {
            // Client::SummonItemIntoInventory(item, -1, 0 ...)
            e.host.act(HostAction::SummonItemIntoInventory {
                client: e.r.id,
                item_id: item as u32,
                charges: -1,
                augments: [0; 6],
                attuned: false,
            });
        }
        e.host.act(HostAction::QuestReward {
            client: e.r.id,
            target,
            coin: [copper, silver, gold, platinum],
            items,
            exp,
            faction,
            reward_faction,
        });
        Ok(())
    });
    m.add_method(
        "Faction",
        |_, e, (faction, value, temp): (i32, i32, Option<i32>)| {
            client_only(e, "Faction")?;
            e.host.act(HostAction::Faction {
                client: e.r.id,
                faction,
                value,
                temp: temp.unwrap_or(0).clamp(0, 255) as u8,
            });
            Ok(())
        },
    );
    // Ding(): the server's Lua Client:Ding is SendSound()
    m.add_method("Ding", |_, e, ()| {
        client_only(e, "Ding")?;
        e.host.act(HostAction::SendSound { client: e.r.id });
        Ok(())
    });
    // Mob::GoToBind is empty for everything but a client; NPC::GoToBind moves the NPC to its spawn point
    m.add_method("GotoBind", |_, e, _: Variadic<Value>| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::Set {
                    key: "GotoBind",
                    args: [0.0; 4],
                },
            });
        }
        Ok(())
    });
    // SetInvul(on) / GetInvul(): an invulnerable NPC takes no damage
    m.add_method("SetInvul", |_, e, on: bool| {
        if matches!(e.r.kind, EntKind::Npc | EntKind::Client) {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetInvul(on),
            });
        }
        Ok(())
    });
    read!("GetInvul", false, |i| i.invul);
    // ClearSpecialAbilities(): Mob::ProcessSpecialAbilities("") starts from nothing
    m.add_method("ClearSpecialAbilities", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::ProcessSpecialAbilities(String::new()),
            });
        }
        Ok(())
    });
    // SendBeginCast(spell_id, cast_time)
    m.add_method("SendBeginCast", |_, e, (spell, cast_time): (u32, u32)| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::BeginCast {
                id: e.r.id,
                spell,
                cast_time,
            });
        }
        Ok(())
    });
    // MerchantOpenShop() / MerchantCloseShop()
    for (name, open) in [("MerchantOpenShop", true), ("MerchantCloseShop", false)] {
        m.add_method(name, move |_, e, ()| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::MerchantOpen(open),
                });
            }
            Ok(())
        });
    }
    // SetTarget(mob)
    m.add_method("SetTarget", |_, e, t: Option<AnyUserData>| {
        if e.r.kind == EntKind::Null {
            return Ok(());
        }
        let target = t
            .and_then(|t| t.borrow::<Ent>().ok().map(|t| t.r))
            .filter(|t| t.kind != EntKind::Null)
            .map_or(0, |t| t.id);
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetTarget(target),
        });
        Ok(())
    });
}
