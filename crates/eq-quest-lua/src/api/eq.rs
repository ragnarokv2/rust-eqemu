//! The `eq` table.

use super::*;

/// The `eq.*` functions of lua_general.cpp this slice binds.
pub(crate) fn install_eq(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    crate::register::install(lua, eq, me.clone())?;
    crate::instance_api::install(lua, eq, me.clone())?;
    crate::expedition_api::install(lua, eq, me.clone())?;
    crate::data_api::install(lua, eq, me.clone())?;
    crate::database_api::install(lua, me.clone())?;
    // lua_register_random: EQ::Random's Int [low, high], Real [low, high), Roll (Int(0, 99) < required),
    // RollReal (Real(0, 1) <= required), Roll0 ([0, max - 1], 0 for max <= 1); drawn from Lua's seeded
    // math.random like ChooseRandom, not the zone's generator
    lua.load(
        r#"
        Random = {}
        function Random.Int(l, h) if l > h then l, h = h, l end return math.random(l, h) end
        function Random.Real(l, h) if l > h then l, h = h, l end return l + math.random() * (h - l) end
        function Random.Roll(r) return Random.Int(0, 99) < r end
        function Random.RollReal(r) return math.random() <= r end
        function Random.Roll0(m) if m - 1 > 0 then return Random.Int(0, m - 1) end return 0 end
        "#,
    )
    .exec()?;
    // lua_register_rulei / ruler / ruleb / rules: Get(enum index); an unknown index reads as 0 / false / ""
    for (table, kind) in [
        ("RuleI", 'I'),
        ("RuleR", 'R'),
        ("RuleB", 'B'),
        ("RuleS", 'S'),
    ] {
        let t = lua.create_table()?;
        let me = me.clone();
        t.set(
            "Get",
            lua.create_function(move |lua, i: i64| {
                let v = me
                    .upgrade()
                    .and_then(|inn| inn.host.rule_at(kind, i))
                    .unwrap_or_default();
                Ok(match kind {
                    'I' => mlua::Value::Integer(v.parse().unwrap_or(0)),
                    'R' => mlua::Value::Number(v.parse().unwrap_or(0.0)),
                    'B' => mlua::Value::Boolean(v == "true"),
                    _ => mlua::Value::String(lua.create_string(&v)?),
                })
            })?,
        )?;
        lua.globals().set(table, t)?;
    }
    crate::cz_api::install(lua, eq, me.clone())?;
    crate::eq_misc::install(lua, eq, me.clone())?;
    crate::eq_spell_api::install(lua, eq, me.clone())?;
    crate::mob_misc_api::install(lua, eq)?;
    crate::task_api::install(lua, eq, me.clone())?;
    crate::name_lookup_api::install(lua, eq, me.clone())?;
    crate::recipe_api::install(lua, eq, me.clone())?;
    crate::eq_lookup_api::install(lua, eq, me.clone())?;
    crate::bot_api::install(lua, eq, me.clone())?;
    crate::mail_api::install(lua, eq, me.clone())?;
    crate::create_npc_api::install(lua, eq, me.clone())?;
    crate::eq_lookup_api::install_popup(lua, eq, me.clone())?;
    crate::eq_world_api::install(lua, eq, me.clone())?;
    crate::lockout_api::install(lua, eq, me.clone())?;
    crate::exp_mod_api::install(lua, eq, me.clone())?;
    crate::recipe_api::install_initiator(lua, eq, me.clone())?;
    let inner = move || -> mlua::Result<Rc<Inner>> {
        me.upgrade()
            .ok_or_else(|| mlua::Error::runtime("quest engine is gone"))
    };
    macro_rules! def {
        ($name:literal, |$lua:ident, $inn:ident, $args:ident : $ty:ty| $body:expr) => {{
            let i = inner.clone();
            eq.set(
                $name,
                lua.create_function(move |$lua, $args: $ty| {
                    let $inn = i()?;
                    $body
                })?,
            )?;
        }};
    }
    // spawn2(npc_type, grid, guard, x, y, z, h) / unique_spawn(...) (QuestManager::spawn2 /
    // unique_spawn): `guard` is unused upstream too (the guard point is the spawn position); the
    // grid is walked when non-zero (spawn2) / positive (unique_spawn). The NPC is made after the
    // event returns under the entity id the host reserves now, so the script gets that NPC back;
    // unique_spawn hands back the NPC of the type that is already there.
    for (name, unique) in [("spawn2", false), ("unique_spawn", true)] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |lua, a: Variadic<Value>| {
                let inn = i()?;
                let n = |k: usize| a.get(k).map_or(0.0, num);
                // QuestManager::spawn2 / unique_spawn: a script of an NPC resumed from a zone
                // state restore spawns nothing (and gets no NPC back)
                let owner = inn.st.borrow().running.last().and_then(|r| r.owner);
                if let Some(o) = owner.filter(|o| o.kind == EntKind::Npc)
                    && inn
                        .host
                        .mob_info(o.id)
                        .is_some_and(|m| m.resumed_from_suspend)
                {
                    return mk(lua, &inn.host, null());
                }
                let npc_type = n(0) as u32;
                let grid = n(1) as i32;
                let slot = inn.host.spawn_slot(npc_type, unique);
                if let Some(crate::host::SpawnSlot::Existing(id)) = slot {
                    return mk(lua, &inn.host, EntRef::npc(id));
                }
                if let Some(crate::host::SpawnSlot::Refused) = slot {
                    return mk(lua, &inn.host, null());
                }
                let id = match slot {
                    Some(crate::host::SpawnSlot::Reserved(id)) => Some(id),
                    _ => None,
                };
                if let Some(id) = id {
                    inn.st.borrow_mut().reserved.push((id, npc_type));
                }
                inn.host.act(HostAction::Spawn {
                    npc_type,
                    pos: [n(3) as f32, n(4) as f32, n(5) as f32, n(6) as f32],
                    unique,
                    grid: if unique && grid < 0 { 0 } else { grid },
                    id,
                });
                mk(lua, &inn.host, id.map_or_else(null, EntRef::npc))
            })?,
        )?;
    }
    def!("set_anim", |_l, inn, a: (u32, i32)| {
        inn.host.act(HostAction::SetAnim {
            npc_type: a.0,
            anim: a.1,
        });
        Ok(())
    });
    // set_proximity(min_x, max_x, min_y, max_y[, min_z, max_z[, enable_say]])
    def!("set_proximity", |_l, inn, a: Variadic<Value>| {
        let n = |k: usize, d: f64| a.get(k).map_or(d, num);
        let say = matches!(a.get(6), Some(Value::Boolean(true)));
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::SetProximity {
                npc: o.id,
                min: [n(0, 0.0) as f32, n(2, 0.0) as f32, n(4, -999999.0) as f32],
                max: [n(1, 0.0) as f32, n(3, 0.0) as f32, n(5, 999999.0) as f32],
                say,
            });
        }
        Ok(())
    });
    // add_area(id, type, min_x, max_x, min_y, max_y, min_z, max_z), remove_area(id), clear_areas()
    def!("add_area", |_l, inn, a: Variadic<Value>| {
        let n = |k: usize| a.get(k).map_or(0.0, num);
        inn.host.act(HostAction::Act {
            id: 0,
            op: crate::ActOp::AddArea {
                id: n(0) as i32,
                kind: n(1) as i32,
                bounds: [
                    n(2) as f32,
                    n(3) as f32,
                    n(4) as f32,
                    n(5) as f32,
                    n(6) as f32,
                    n(7) as f32,
                ],
            },
        });
        Ok(())
    });
    def!("remove_area", |_l, inn, id: i32| {
        inn.host.act(HostAction::Act {
            id: 0,
            op: crate::ActOp::RemoveArea(id),
        });
        Ok(())
    });
    def!("clear_areas", |_l, inn, _a: ()| {
        inn.host.act(HostAction::Act {
            id: 0,
            op: crate::ActOp::ClearAreas,
        });
        Ok(())
    });
    def!("clear_proximity", |_l, inn, _a: ()| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::ClearProximity { npc: o.id });
        }
        Ok(())
    });
    for (name, enable) in [
        ("enable_proximity_say", true),
        ("disable_proximity_say", false),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, _a: ()| {
                i()?.host.act(HostAction::ProximitySay { enable });
                Ok(())
            })?,
        )?;
    }
    def!("modify_npc_stat", |_l, inn, a: (String, String)| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::ModifyNpcStat {
                id: o.id,
                stat: a.0,
                value: a.1,
            });
        }
        Ok(())
    });
    def!("depop", |_l, inn, a: Variadic<Value>| {
        // depop([npc_type_id]): the running NPC when no id is given
        let id = a.first().map(num).unwrap_or(0.0) as u32;
        if id == 0 {
            if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
                inn.host.act(HostAction::Depop {
                    id: o.id,
                    start_timer: false,
                });
            }
        } else {
            inn.host.act(HostAction::DepopType {
                npc_type: id,
                start_timer: false,
                all: false,
            });
        }
        Ok(())
    });
    def!("depop_with_timer", |_l, inn, a: Variadic<Value>| {
        let id = a.first().map(num).unwrap_or(0.0) as u32;
        if id == 0 {
            if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
                inn.host.act(HostAction::Depop {
                    id: o.id,
                    start_timer: true,
                });
            }
        } else {
            inn.host.act(HostAction::DepopType {
                npc_type: id,
                start_timer: true,
                all: false,
            });
        }
        Ok(())
    });
    // depop_zone(start_spawn_timer) / repop_zone([is_forced])
    def!("depop_zone", |_l, inn, start: Option<bool>| {
        inn.host.act(HostAction::DepopZone {
            start_timer: start.unwrap_or(false),
        });
        Ok(())
    });
    def!("repop_zone", |_l, inn, forced: Option<bool>| {
        inn.host.act(HostAction::RepopZone {
            forced: forced.unwrap_or(false),
        });
        Ok(())
    });
    // zone_marquee(type, message[, duration]) / (type, priority, fade_in, fade_out, duration, message)
    def!("zone_marquee", |_l, inn, a: Variadic<Value>| {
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
        for c in inn.host.entities(EntKind::Client) {
            inn.host.act(HostAction::Marquee {
                client: c.id,
                typ: n(0),
                priority,
                fade_in,
                fade_out,
                duration,
                text: text.clone(),
            });
        }
        Ok(())
    });
    // get_item_name(item_id)
    def!("get_item_name", |_l, inn, id: u32| {
        Ok(inn
            .host
            .data_call(DataCall::ItemName { item_id: id })
            .unwrap_or_else(|| "INVALID ITEM ID IN GETITEMNAME".into()))
    });
    def!("depop_all", |_l, inn, a: Variadic<Value>| {
        let id = a.first().map(num).unwrap_or(0.0) as u32;
        inn.host.act(HostAction::DepopType {
            npc_type: id,
            start_timer: false,
            all: true,
        });
        Ok(())
    });
    // signal(npc_type, signal[, wait]): QuestManager::signalwith (a wait of 0 or less is 0)
    def!("signal", |_l, inn, a: (u32, i32, Option<i32>)| {
        inn.host.act(HostAction::SignalNpcType {
            npc_type: a.0,
            signal: a.1,
            wait_ms: a.2.unwrap_or(0).max(0) as u32,
        });
        Ok(())
    });
    // ChooseRandom(...): one of the arguments at random (Lua's math.random, seeded at startup;
    // the clock alone gave every call in the same millisecond the same pick)
    def!("ChooseRandom", |l, _inn, a: Variadic<Value>| {
        if a.is_empty() {
            return Ok(Value::Nil);
        }
        let random: mlua::Function = l.globals().get::<mlua::Table>("math")?.get("random")?;
        let k: usize = random.call(a.len())?;
        Ok(a[k.clamp(1, a.len()) - 1].clone())
    });
    // popup(title, text[, popup_id[, buttons[, duration]]]): QuestManager::popup, to the initiator
    // only (nothing without one)
    def!("popup", |_l,
                   inn,
                   a: (
        String,
        String,
        Option<u32>,
        Option<u32>,
        Option<u32>
    )| {
        let (title, text, popup_id, buttons, duration) = a;
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        if let Some(o) = o.filter(|o| o.kind == EntKind::Client) {
            inn.host.act(HostAction::PopupToClient {
                client: o.id,
                title,
                text,
                popup_id: popup_id.unwrap_or(0),
                buttons: buttons.unwrap_or(0),
                duration: duration.unwrap_or(0),
            });
        }
        Ok(())
    });
    // is_task_active(task) / is_task_activity_active(task, activity): the initiator's tasks
    // (QuestManager::istaskactive / istaskactivityactive; false without a client initiator)
    // merchant_set_item(npc_type_id, item_id[, quantity])
    def!(
        "merchant_set_item",
        |_l, inn, a: (u32, u32, Option<u32>)| {
            inn.host.act(HostAction::MerchantSetItem {
                npc_type_id: a.0,
                item_id: a.1,
                quantity: a.2.unwrap_or(0),
            });
            Ok(())
        }
    );
    // merchant_count_item(npc_type_id, item_id)
    def!("merchant_count_item", |_l, inn, a: (u32, u32)| {
        Ok(inn
            .host
            .mob_get(0, "MerchantCountItem", [f64::from(a.0), f64::from(a.1)])
            .map_or(0, |v| v as i64))
    });
    // get_level(type): QuestManager::getlevel of the client initiator (0 without one)
    def!("get_level", |_l, inn, kind: i64| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        Ok(o.filter(|o| o.kind == EntKind::Client)
            .and_then(|o| inn.host.mob_get(o.id, "QuestGetLevel", [kind as f64, 0.0]))
            .map_or(0, |v| v as i64))
    });
    // fly_mode(mode): QuestManager::FlyMode on the initiator, else the owner
    def!("fly_mode", |_l, inn, mode: i32| {
        let r = inn
            .st
            .borrow()
            .running
            .last()
            .map(|r| (r.initiator, r.owner));
        let who = r
            .and_then(|(i, o)| i.or(o))
            .filter(|m| m.kind != EntKind::Null);
        if let Some(m) = who {
            inn.host.act(HostAction::MobOp {
                id: m.id,
                op: MobOp::FlyMode(mode as i8),
            });
        }
        Ok(())
    });
    def!("is_task_active", |_l, inn, task: i64| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        Ok(o.filter(|o| o.kind == EntKind::Client)
            .and_then(|o| inn.host.mob(o.id))
            .is_some_and(|i| i.tasks_active.iter().any(|&t| i64::from(t) == task)))
    });
    def!("is_task_activity_active", |_l, inn, a: (i64, i64)| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        Ok(o.filter(|o| o.kind == EntKind::Client)
            .and_then(|o| inn.host.mob(o.id))
            .is_some_and(|i| {
                i.task_activities_active
                    .iter()
                    .any(|&(t, x)| i64::from(t) == a.0 && i64::from(x) == a.1)
            }))
    });
    // self_cast(spell): the initiator casts the spell on itself (QuestManager::selfcast)
    def!("self_cast", |_l, inn, spell: u32| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        if let Some(o) = o.filter(|o| o.kind != EntKind::Null)
            && inn.host.is_valid_spell(spell)
        {
            inn.host.act(HostAction::SpellFinished {
                caster: o.id,
                target: o.id,
                spell,
                resist_adjust: 0,
                is_proc: false,
                slot: 22,
                mana_used: 0,
            });
        }
        Ok(())
    });
    // cast_spell(spell, target): QuestManager::castspell, the owner finishes the spell on an existing mob
    def!("cast_spell", |_l, inn, a: (u32, u32)| {
        let (spell, target) = a;
        let o = inn.st.borrow().running.last().and_then(|r| r.owner);
        if let Some(o) = o.filter(|o| o.kind != EntKind::Null)
            && inn.host.is_valid_spell(spell)
            && inn.host.mob(target).is_some()
        {
            inn.host.act(HostAction::SpellFinished {
                caster: o.id,
                target,
                spell,
                resist_adjust: 0,
                is_proc: false,
                slot: 22,
                mana_used: 0,
            });
        }
        Ok(())
    });
    // get_initiator(): the client that started the running script (QuestManager::GetInitiator)
    // handin(required): QuestManager::handin on the running NPC and its initiator
    def!("handin", |lua, inn, required: Value| {
        let (owner, initiator) = inn
            .st
            .borrow()
            .running
            .last()
            .map_or((None, None), |r| (r.owner, r.initiator));
        crate::handin::eq_handin(lua, &inn.host, owner, initiator, required)
    });
    // get_player_corpse_count / get_player_buried_corpse_count(char_id): 0 for char id 0
    for (name, buried) in [
        ("get_player_corpse_count", false),
        ("get_player_buried_corpse_count", true),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, char_id: u32| {
                let inn = i()?;
                if char_id == 0 {
                    return Ok(0i64);
                }
                Ok(inn
                    .host
                    .data_call(DataCall::CorpseCount { char_id, buried })
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(0))
            })?,
        )?;
    }
    // bury_player_corpse(char_id): QuestManager::buryplayercorpse, true when a corpse was buried
    def!("bury_player_corpse", |_l, inn, char_id: u32| {
        if char_id == 0 {
            return Ok(false);
        }
        let corpse_id = inn
            .host
            .data_call(DataCall::BuryFirstCorpse { char_id })
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);
        if corpse_id == 0 {
            return Ok(false);
        }
        inn.host
            .act(HostAction::DepopBuriedCorpse { char_id, corpse_id });
        Ok(true)
    });
    // summon_buried_player_corpse(char_id, x, y, z, h): returns nothing (the Lua wrapper drops
    // QuestManager's result)
    def!("summon_buried_player_corpse", |_l,
                                         inn,
                                         a: (
        u32,
        f32,
        f32,
        f32,
        f32
    )| {
        if a.0 != 0 {
            inn.host.act(HostAction::SummonBuriedCorpse {
                char_id: a.0,
                pos: [a.1, a.2, a.3, a.4],
            });
        }
        Ok(())
    });
    // add_ldon_points(theme, points) / add_ldon_win / add_ldon_loss / remove_ldon_win /
    // remove_ldon_loss (theme): QuestManager's, on the initiator only
    def!("add_ldon_points", |_l, inn, a: (u32, i32)| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        if let Some(o) = o.filter(|o| o.kind == EntKind::Client) {
            inn.host.act(HostAction::LdonPoints {
                client: o.id,
                theme: a.0,
                points: a.1,
            });
        }
        Ok(())
    });
    for (name, win, remove) in [
        ("add_ldon_win", true, false),
        ("add_ldon_loss", false, false),
        ("remove_ldon_win", true, true),
        ("remove_ldon_loss", false, true),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, t: u32| {
                let inn = i()?;
                let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
                if let Some(o) = o.filter(|o| o.kind == EntKind::Client) {
                    inn.host.act(HostAction::LdonWinLoss {
                        client: o.id,
                        theme: t,
                        win,
                        remove,
                    });
                }
                Ok(())
            })?,
        )?;
    }
    def!("get_initiator", |lua, inn, _a: ()| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        mk(lua, &inn.host, o.unwrap_or_else(null))
    });
    // check_title(set) / enable_title(set): the initiator's title sets (QuestManager::checktitle)
    // eq.is_door_open(door_id): Perl's quest::isdooropen (the C++ Lua leaves it out), the door's state as the
    // running event found it; false for a door the zone does not have
    def!("is_door_open", |_l, inn, door_id: u32| {
        Ok(inn.host.door_info(door_id).is_some_and(|d| d.open))
    });
    def!("check_title", |_l, inn, set: i32| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        Ok(o.and_then(|o| inn.host.mob(o.id)).is_some_and(|i| {
            inn.host
                .data_call(DataCall::TitleCheck {
                    char_id: i.character_id,
                    title_set: set,
                })
                .as_deref()
                == Some("1")
        }))
    });
    def!("check_name_filter", |_l, inn, name: String| {
        Ok(inn.host.data_call(DataCall::NameFilter { name }).as_deref() == Some("1"))
    });
    // safe_move(): QuestManager::safemove, the initiator goes to the zone's safe point;
    // track_npc(entity_id): QuestManager::TrackNPC, the initiator's tracking target
    let initiator_set = |inn: &Inner, key: &'static str, v: u32| -> mlua::Result<()> {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.initiator)
            && o.kind == EntKind::Client
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::Set {
                    key,
                    args: [f64::from(v), 0.0, 0.0, 0.0],
                },
            });
        }
        Ok(())
    };
    def!("safe_move", |_l, inn, _a: ()| initiator_set(
        &inn,
        "GoToSafeCoords",
        0
    ));
    def!("track_npc", |_l, inn, id: u32| initiator_set(
        &inn,
        "SetTrackingID",
        id
    ));
    // remove_title(set): QuestManager::removetitle, Client::RemoveTitle of the initiator
    def!("remove_title", |_l, inn, set: i32| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.initiator)
            && o.kind == EntKind::Client
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::Set {
                    key: "RemoveTitle",
                    args: [f64::from(set), 0.0, 0.0, 0.0],
                },
            });
        }
        Ok(())
    });
    def!("enable_title", |_l, inn, set: i32| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        if let Some(i) = o.and_then(|o| inn.host.mob(o.id)) {
            inn.host.data_call(DataCall::TitleEnable {
                char_id: i.character_id,
                title_set: set,
            });
        }
        Ok(())
    });
    // get_owner(): the mob the running script belongs to (QuestManager::GetOwner)
    // get_class_name(class[, level]) = GetClassIDName
    def!("get_class_name", |_l, inn, a: (u8, Option<u8>)| {
        Ok(inn.host.class_name_level(a.0, a.1.unwrap_or(0)))
    });
    // item_link(item_id | ItemInst[, charges, aug1..aug5]): the chat link of the item
    // shortcut: charges and augments are not put into the link
    def!("item_link", |_l, inn, a: Variadic<Value>| {
        let id = match a.first() {
            Some(Value::Integer(i)) => *i as u32,
            Some(Value::Number(n)) => *n as u32,
            Some(Value::UserData(u)) => u
                .borrow::<ItemInst>()
                .ok()
                .and_then(|i| i.info.as_ref().map(|i| i.id))
                .unwrap_or(0),
            _ => 0,
        };
        // QuestManager::varlink: an item id that does not resolve gives this text, not ""
        let link = inn.host.item_link(id);
        Ok(if link.is_empty() {
            "INVALID ITEM ID IN VARLINK".to_string()
        } else {
            link
        })
    });
    def!("get_owner", |lua, inn, _a: ()| {
        let o = inn.st.borrow().running.last().and_then(|r| r.owner);
        mk(lua, &inn.host, o.unwrap_or_else(null))
    });
    def!("get_entity_list", |lua, inn, _a: ()| {
        lua.create_userdata(EntityList {
            host: inn.host.clone(),
            inner: Some(inn.me.clone()),
        })
    });
    // say_link(text[, silent[, link_name]]) = Saylink::Create(text, silent, link_name), and
    // silent_say_link(text[, link_name]) = Saylink::Silent: an empty link name is the text. The link
    // itself comes from the zone (the `saylink` row and the client's link body); with no zone to
    // ask the script gets the link name alone.
    def!(
        "say_link",
        |_l, inn, a: (String, Option<bool>, Option<String>)| {
            Ok(say_link(&inn, a.0, a.1.unwrap_or(false), a.2))
        }
    );
    def!(
        "silent_say_link",
        |_l, inn, a: (String, Option<String>)| Ok(say_link(&inn, a.0, true, a.1))
    );
    // quest globals (questmgr.cpp setglobal / delglobal, lua_general.cpp get_qglobals): the
    // `quest_globals` table through the host. The ids come from the running quest: its owner's npc
    // type, the initiating client's character (or minus the npc type when no client started it)
    // and this zone; the options bits widen them to "all" (0).
    def!("set_global", |_l, inn, a: (String, Value, i32, String)| {
        let (name, value, options, duration) = a;
        let (mut npc_id, mut char_id, mut zone_id) = qg_ids(&inn);
        // options outside 0-7: upstream prints an error and keeps the defaults
        if (0..=7).contains(&options) {
            if options & 1 != 0 {
                npc_id = 0;
            }
            if options & 2 != 0 {
                char_id = 0;
            }
            if options & 4 != 0 {
                zone_id = 0;
            }
        }
        inn.host.data_call(DataCall::GlobalSet {
            name,
            value: lua_text(&value),
            npc_id,
            char_id,
            zone_id,
            duration,
        });
        Ok(())
    });
    def!("delete_global", |_l, inn, name: String| {
        let (npc_id, char_id, zone_id) = qg_ids(&inn);
        inn.host.data_call(DataCall::GlobalDelete {
            name,
            npc_id,
            char_id,
            zone_id,
        });
        Ok(())
    });
    // get_qglobals([npc][, client]): every unexpired global visible to that npc type / character /
    // this zone; a name set at several levels takes the zone's, then the character's, then the npc's
    def!("get_qglobals", |lua, inn, a: Variadic<Value>| {
        let (mut npc_id, mut char_id) = (0u32, 0i32);
        for v in a.iter() {
            let Value::UserData(u) = v else { continue };
            let Ok(e) = u.borrow::<Ent>() else { continue };
            let info = inn.host.mob(e.r.id);
            match e.r.kind {
                EntKind::Npc => npc_id = info.map_or(0, |i| i.npc_type_id),
                EntKind::Client => char_id = info.map_or(0, |i| i.character_id as i32),
                _ => {}
            }
        }
        let zone_id = inn.host.zone_ids().0;
        let t = lua.create_table()?;
        let rows = inn
            .host
            .data_call(DataCall::GlobalsAll {
                npc_id,
                char_id,
                zone_id,
            })
            .unwrap_or_default();
        let mut parts = rows.split('\0');
        while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
            t.set(k, v)?;
        }
        Ok(t)
    });
    // eq.start(grid) / eq.stop(): the NPC the running quest belongs to walks its grid / stops
    def!("start", |_l, inn, grid: i32| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::AssignWaypoints(grid),
            });
        }
        Ok(())
    });
    def!("stop", |_l, inn, _a: ()| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::StopWandering,
            });
        }
        Ok(())
    });
    // eq.wear_change(slot, texture[, hero_forge_model[, elite_material]]): QuestManager::wearchange, the
    // owner's Mob::WearChange and, for an NPC, NPC::NPCSlotTexture (the weapon model of slot 7 / 8)
    def!(
        "wear_change",
        |_l, inn, a: (f64, f64, Option<f64>, Option<f64>)| {
            if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
                inn.host.act(HostAction::MobOp {
                    id: o.id,
                    op: MobOp::Set {
                        key: "wear_change",
                        args: [a.0, a.1, a.2.unwrap_or(0.0), a.3.unwrap_or(0.0)],
                    },
                });
            }
            Ok(())
        }
    );
    // eq.follow(entity_id[, distance]) / eq.stop_follow(): the NPC the running quest belongs to
    def!("follow", |_l, inn, a: (u32, Option<i32>)| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::Follow {
                    target: a.0,
                    distance: a.1.unwrap_or(10),
                },
            });
        }
        Ok(())
    });
    def!("stop_follow", |_l, inn, _a: ()| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::StopFollow,
            });
        }
        Ok(())
    });
    // enable_spawn2(id) / disable_spawn2(id)
    def!("enable_spawn2", |_l, inn, id: u32| {
        inn.host.act(HostAction::Spawn2Enabled {
            spawn2_id: id,
            enabled: true,
        });
        Ok(())
    });
    def!("disable_spawn2", |_l, inn, id: u32| {
        inn.host.act(HostAction::Spawn2Enabled {
            spawn2_id: id,
            enabled: false,
        });
        Ok(())
    });
    // update_task_activity(task_id, activity_id, count): `lua_update_task_activity(task, activity, count)` ->
    // QuestManager::updatetaskactivity on the quest initiator. The four argument form
    // (character_id, task_id, activity_id, count) is not upstream's; it is kept for callers that name the character.
    def!("update_task_activity", |_l, inn, a: mlua::Variadic<i64>| {
        let (client, task_id, activity_id, count) = if a.len() >= 4 {
            let target = inn
                .host
                .entities(EntKind::Client)
                .into_iter()
                .find(|r| {
                    inn.host
                        .mob(r.id)
                        .is_some_and(|i| i64::from(i.character_id) == a[0])
                })
                .map(|r| r.id);
            (target, a[1], a[2], a[3])
        } else if a.len() == 3 {
            let initiator = inn
                .st
                .borrow()
                .running
                .last()
                .and_then(|r| r.initiator)
                .filter(|o| o.kind == EntKind::Client)
                .map(|o| o.id);
            (initiator, a[0], a[1], a[2])
        } else {
            (None, 0, 0, 0)
        };
        if let Some(client) = client {
            inn.host.act(HostAction::TaskActivity {
                client,
                task_id: task_id as u32,
                activity_id: activity_id as u32,
                count: count as i32,
            });
        }
        Ok(())
    });
    def!("set_time", |_l, inn, a: (i64, i64, Option<bool>)| {
        inn.host.act(HostAction::SetTime {
            hour: a.0 as u8,
            minute: a.1 as u8,
            update_world: a.2.unwrap_or(true),
        });
        Ok(())
    });
    def!("update_spawn_timer", |_l, inn, a: (u32, u32)| {
        inn.host.act(HostAction::UpdateSpawnTimer {
            spawn2_id: a.0,
            ms: a.1,
        });
        Ok(())
    });
    // get_spawn_condition(zone, instance, condition): 0 when it does not exist
    def!("get_spawn_condition", |_l, inn, a: (String, u32, u16)| {
        Ok(inn
            .host
            .data_call(DataCall::SpawnConditionGet {
                zone: a.0,
                instance: a.1,
                condition: a.2,
            })
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(0))
    });
    // toggle_spawn_event(event_id, enable[, strict[, reset_base]])
    def!("toggle_spawn_event", |_l,
                                inn,
                                a: (
        u32,
        bool,
        Option<bool>,
        Option<bool>
    )| {
        inn.host.act(HostAction::ToggleSpawnEvent {
            event_id: a.0,
            enabled: a.1,
            strict: a.2.unwrap_or(false),
            reset_base: a.3.unwrap_or(false),
        });
        Ok(())
    });
    def!("discord_send", |_l, inn, a: (String, String)| {
        inn.host.act(HostAction::DiscordSend {
            webhook: a.0,
            message: a.1,
        });
        Ok(())
    });
    def!("spawn_from_spawn2", |_l, inn, a: u32| {
        inn.host.act(HostAction::SpawnFromSpawn2 { spawn2_id: a });
        Ok(())
    });
    def!("spawn_condition", |_l, inn, a: (String, u32, u16, i16)| {
        inn.host.act(HostAction::SpawnCondition {
            zone: a.0,
            instance: a.1,
            condition: a.2,
            value: a.3,
        });
        Ok(())
    });
    def!("do_anim", |_l,
                     inn,
                     a: (
        i32,
        Option<i32>,
        Option<bool>,
        Option<i32>
    )| {
        // QuestManager::doanim: the animation of the mob the running quest belongs to
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
            inn.host.act(HostAction::DoAnim {
                id: o.id,
                anim: a.0,
                speed: a.1.unwrap_or(0),
            });
        }
        Ok(())
    });
    def!("create_ground_object", |_l,
                                  inn,
                                  a: (
        u32,
        f32,
        f32,
        f32,
        f32,
        Option<u32>
    )| {
        inn.host.act(HostAction::CreateGroundObject {
            item: a.0,
            pos: [a.1, a.2, a.3, a.4],
            decay_ms: a.5.unwrap_or(300_000),
        });
        // the entity id is not known until the zone has made the object
        Ok(0u32)
    });
    // create_ground_object_from_model(model, x, y, z, heading[, type[, decay_time]]) -> the entity id
    def!("create_ground_object_from_model", |_l,
                                             inn,
                                             a: (
        String,
        f32,
        f32,
        f32,
        f32,
        Option<u8>,
        Option<u32>
    )| {
        let id = inn.host.reserve_entity_id();
        if id != 0 {
            inn.host.act(HostAction::CreateModelObject {
                entity_id: id,
                model: a.0,
                pos: [a.1, a.2, a.3, a.4],
                kind: u32::from(a.5.unwrap_or(0)),
                decay_ms: a.6.unwrap_or(0),
            });
        }
        Ok(id)
    });
    // create_door(model, x, y, z, heading[, open_type[, size]]) -> the entity id (type 58, size 100 by default)
    def!("create_door", |_l,
                         inn,
                         a: (
        String,
        f32,
        f32,
        f32,
        f32,
        Option<u8>,
        Option<u16>
    )| {
        let id = inn.host.reserve_entity_id();
        if id != 0 {
            inn.host.act(HostAction::CreateDoor {
                entity_id: id,
                model: a.0,
                pos: [a.1, a.2, a.3, a.4],
                open_type: i16::from(a.5.unwrap_or(58)),
                size: a.6.unwrap_or(100),
            });
        }
        Ok(id)
    });
    def!("zone_emote", |_l, inn, a: (u32, String)| {
        inn.host.act(HostAction::ZoneEmote {
            color: a.0,
            msg: a.1,
        });
        Ok(())
    });
    def!("world_emote", |_l, inn, a: (u32, String)| {
        inn.host.act(HostAction::ZoneEmote {
            color: a.0,
            msg: a.1,
        });
        Ok(())
    });
    for (name, inc) in [
        ("set_next_hp_event", false),
        ("set_next_inc_hp_event", true),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, percent: i32| {
                let inn = i()?;
                if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
                    inn.host.act(HostAction::SetNextHpEvent {
                        npc: o.id,
                        percent,
                        inc,
                    });
                }
                Ok(())
            })?,
        )?;
    }
    // is_npc_spawned({type ids}): is any NPC of those types in the zone
    def!("is_npc_spawned", |_l, inn, a: mlua::Table| {
        let ids: Vec<u32> = a.sequence_values::<u32>().filter_map(Result::ok).collect();
        Ok(inn
            .st
            .borrow()
            .reserved
            .iter()
            .any(|(_, t)| ids.contains(t))
            || npc_list(&inn.host)
                .into_iter()
                .any(|r| ids.contains(&inn.host.npc_type_id(r.id))))
    });
    def!("get_zone_short_name", |_l, inn, _a: ()| Ok(inn
        .host
        .zone_short_name()));
    def!("get_zone_id", |_l, inn, _a: ()| Ok(inn.host.zone_ids().0));
    def!("get_zone_id_by_name", |_l, inn, a: String| Ok(inn
        .host
        .zone_id_by_name(&a)));
    // ZoneLongName(zone_id, true): "UNKNOWN" for a zone id the store does not have
    def!("get_zone_short_name_by_id", |_l, inn, a: u32| Ok(inn
        .host
        .zone_short_name_by_id(a)
        .unwrap_or_else(|| "UNKNOWN".to_string())));
    def!("get_zone_long_name_by_name", |_l, inn, a: String| {
        let id = inn.host.zone_id_by_name(&a);
        Ok(inn
            .host
            .zone_long_name_by_id(id)
            .unwrap_or_else(|| "UNKNOWN".to_string()))
    });
    def!("get_zone_weather", |_l, inn, _a: ()| Ok(inn
        .host
        .zone_weather()));
    def!("get_spell_name", |_l, inn, a: u32| {
        Ok(inn
            .host
            .spell_name(a)
            .unwrap_or_else(|| "INVALID SPELL ID IN GETSPELLNAME".to_string()))
    });
    def!("is_beneficial_spell", |_l, inn, a: u32| Ok(inn
        .host
        .spell_is_beneficial(a)));
    def!("get_race_name", |_l, inn, a: u16| Ok(inn.host.race_name(a)));
    def!("clock", |_l, _inn, _a: ()| {
        // seconds since the epoch with milliseconds (gettimeofday)
        Ok(std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_millis() as f64 / 1000.0))
    });
    def!("get_zone_long_name_by_id", |_l, inn, a: u32| Ok(inn
        .host
        .zone_long_name_by_id(a)
        .unwrap_or_else(|| "UNKNOWN".to_string())));
    // get_zone_safe_x/y/z/heading(zone_id[, version])
    for (name, field) in [
        ("get_zone_safe_x", 0usize),
        ("get_zone_safe_y", 1),
        ("get_zone_safe_z", 2),
        ("get_zone_safe_heading", 3),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, (zone_id, version): (u32, Option<i32>)| {
                Ok(i()?.host.zone_safe_coords(zone_id, version.unwrap_or(0))[field])
            })?,
        )?;
    }
    def!("get_zone_instance_id", |_l, inn, _a: ()| Ok(inn
        .host
        .zone_ids()
        .1));
    def!("get_zone_long_name", |_l, inn, _a: ()| Ok(inn
        .host
        .zone_ids()
        .2));
    def!("get_zone_instance_version", |_l, inn, _a: ()| Ok(inn
        .host
        .instance_version()));
    // train_discs(max_level[, min_level = 1]): QuestManager::traindiscs, Client::LearnDisciplines of the
    // initiator; the count of disciplines learned
    def!("train_discs", |_l, inn, a: (u32, Option<u32>)| {
        let (max, min) = (f64::from(a.0), f64::from(a.1.unwrap_or(1)));
        let Some(o) = inn
            .st
            .borrow()
            .running
            .last()
            .and_then(|r| r.initiator)
            .filter(|o| o.kind == EntKind::Client)
        else {
            return Ok(0);
        };
        let n = inn
            .host
            .mob_get(o.id, "LearnDisciplinesCount", [min, max])
            .unwrap_or(0.0) as u32;
        inn.host.act(HostAction::MobOp {
            id: o.id,
            op: MobOp::Set {
                key: "LearnDisciplines",
                args: [min, max, 0.0, 0.0],
            },
        });
        Ok(n)
    });
    // active_speak_task() / active_speak_activity(task_id): QuestManager::activespeaktask / activespeakactivity,
    // the initiator's task (0: none) or activity (-1: none) to speak with the running NPC
    let speak = |inn: &Inner, key: &'static str, task: i32| -> mlua::Result<i32> {
        let none = if key == "ActiveSpeakTask" { 0 } else { -1 };
        let (owner, init) = inn
            .st
            .borrow()
            .running
            .last()
            .map_or((None, None), |r| (r.owner, r.initiator));
        let (Some(o), Some(c)) = (
            owner.filter(|o| o.kind == EntKind::Npc),
            init.filter(|c| c.kind == EntKind::Client),
        ) else {
            return Ok(0);
        };
        if inn.host.rule("TaskSystem:EnableTaskSystem").as_deref() != Some("true") {
            return Ok(0);
        }
        Ok(inn
            .host
            .mob_get(c.id, key, [f64::from(o.id), f64::from(task)])
            .map_or(none, |v| v as i32))
    };
    def!("active_speak_task", |_l, inn, _a: ()| speak(
        &inn,
        "ActiveSpeakTask",
        0
    ));
    def!("active_speak_activity", |_l, inn, task: i32| speak(
        &inn,
        "ActiveSpeakActivity",
        task
    ));
    // rename(name): QuestManager::rename, Client::ChangeFirstName of the initiator
    def!("rename", |_l, inn, name: String| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.initiator)
            && o.kind == EntKind::Client
        {
            inn.host.act(HostAction::Rename { client: o.id, name });
        }
        Ok(())
    });
    // send_channel_message([from[, to]], channel, guild_id, language, language_skill, message):
    // QuestManager::SendChannelMessage; send_player_handin_event(): QuestManager::SendPlayerHandinEvent, which
    // does nothing
    def!("send_channel_message", |_l, inn, a: Variadic<Value>| {
        let mut a: Vec<Value> = a.into_iter().collect();
        let mut from = 0;
        let mut to = None;
        if let Some(Value::UserData(u)) = a.first() {
            from = crate::entity_ref(u)
                .filter(|r| r.kind == EntKind::Client)
                .map_or(0, |r| r.id);
            a.remove(0);
            if let Some(Value::String(t)) = a.first()
                && a.len() > 5
            {
                to = Some(t.to_str()?.to_string());
                a.remove(0);
            }
        }
        let num = |v: Option<&Value>| match v {
            Some(Value::Integer(i)) => *i,
            Some(Value::Number(n)) => *n as i64,
            _ => 0,
        };
        let Some(Value::String(m)) = a.get(4) else {
            return Ok(());
        };
        inn.host.act(HostAction::SendChannelMessage {
            from,
            to,
            channel: num(a.first()) as u8,
            guild_id: num(a.get(1)) as u32,
            language: num(a.get(2)) as u8,
            language_skill: num(a.get(3)) as u8,
            message: m.to_str()?.to_string(),
        });
        Ok(())
    });
    def!("send_player_handin_event", |_l, _inn, _a: ()| Ok(()));
    // get_quest_item() / get_quest_spell(): QuestManager::GetQuestItem / GetQuestSpell, the item (spell) of the
    // running item (spell) event; a null one otherwise
    def!("get_quest_item", |_l, inn, _a: ()| {
        let item = inn.st.borrow().running.last().and_then(|r| r.item.clone());
        Ok(item.map_or_else(ItemInst::default, |(info, exp)| {
            let mut i = ItemInst::new(info);
            i.exp = exp;
            i
        }))
    });
    def!("get_quest_spell", |_l, inn, _a: ()| {
        let spell = inn.st.borrow().running.last().and_then(|r| r.spell);
        Ok(match spell {
            Some(id) => crate::bindings::Spell {
                id,
                valid: inn.host.is_valid_spell(id),
            },
            None => crate::bindings::Spell {
                id: 0,
                valid: false,
            },
        })
    });
    // collect_items(item_id, remove): QuestManager::collectitems, the count of the item in the initiator's
    // general and bag slots (a stack counts its charges); with remove, those items are deleted
    def!("collect_items", |_l, inn, a: (u32, bool)| {
        let Some(o) = inn
            .st
            .borrow()
            .running
            .last()
            .and_then(|r| r.initiator)
            .filter(|o| o.kind == EntKind::Client)
        else {
            return Ok(0);
        };
        let n = inn
            .host
            .mob_get(o.id, "CollectItemsCount", [f64::from(a.0), 0.0])
            .unwrap_or(0.0) as i32;
        if a.1 && n > 0 {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::Set {
                    key: "CollectItemsRemove",
                    args: [f64::from(a.0), 0.0, 0.0, 0.0],
                },
            });
        }
        Ok(n)
    });
    // summon_all_player_corpses(char_id, x, y, z, h): QuestManager::summonallplayercorpses
    def!("summon_all_player_corpses", |_l,
                                       inn,
                                       a: (
        u32,
        f32,
        f32,
        f32,
        f32
    )| {
        if a.0 != 0 {
            inn.host.act(HostAction::SummonAllCorpses {
                char_id: a.0,
                pos: [a.1, a.2, a.3, a.4],
            });
        }
        Ok(())
    });
    // update_zone_header(type, value): QuestManager::UpdateZoneHeader
    def!("update_zone_header", |_l, inn, a: (String, String)| {
        inn.host.act(HostAction::UpdateZoneHeader {
            key: a.0,
            value: a.1,
        });
        Ok(())
    });
    // voice_tell(to, macro, race, gender): QuestManager::voicetell, the owner's voice macro to a client
    def!("voice_tell", |_l, inn, a: (String, u32, u32, u32)| {
        if let Some(o) = inn
            .st
            .borrow()
            .running
            .last()
            .and_then(|r| r.owner)
            .filter(|o| o.kind != EntKind::Null)
        {
            inn.host.act(HostAction::VoiceTell {
                owner: o.id,
                to: a.0,
                macro_num: a.1,
                voice: a.2.wrapping_mul(2).wrapping_add(a.3),
            });
        }
        Ok(())
    });
    // set_content_flag(name, enabled): WorldContentService::SetContentFlag
    def!("set_content_flag", |_l, inn, a: (String, bool)| {
        inn.host.act(HostAction::SetContentFlag {
            name: a.0,
            enabled: a.1,
        });
        Ok(())
    });
    // set_rule(name, value): RuleManager::SetRule (this zone only, not saved)
    def!("set_rule", |_l, inn, a: (String, String)| {
        inn.host.act(HostAction::SetRule {
            name: a.0,
            value: a.1,
        });
        Ok(())
    });
    def!("get_rule", |_l, inn, a: String| Ok(inn
        .host
        .rule(&a)
        .unwrap_or_default()));
    def!("debug", |_l, inn, a: (String, Option<i32>)| {
        // lua_debug (lua_general.cpp:1602-1611): the QuestDebug category, not an error
        inn.host.log_debug(a.1.unwrap_or(1), &a.0);
        Ok(())
    });
    def!("seconds", |_l, _inn, a: Value| {
        Ok(match &a {
            Value::String(s) => seconds(s.to_str()?.as_ref()),
            v => num(v) as u64,
        })
    });
    def!("commify", |_l, _inn, a: String| {
        let (neg, d) = match a.strip_prefix('-') {
            Some(r) => (true, r.to_string()),
            None => (false, a.clone()),
        };
        let mut out = String::new();
        for (i, c) in d.chars().enumerate() {
            if i > 0 && (d.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        Ok(if neg { format!("-{out}") } else { out })
    });
    def!("split", |lua, _inn, a: (String, String)| {
        let t = lua.create_table()?;
        for (i, p) in a.0.split(a.1.as_str()).enumerate() {
            t.set(i + 1, p)?;
        }
        Ok(t)
    });
    def!("stop_all_timers", |_l, inn, _a: Variadic<Value>| {
        // the owner is copied out first: a borrow held by the `if let` would panic the borrow_mut
        let owner = inn.st.borrow().running.last().and_then(|r| r.owner);
        if let Some(o) = owner {
            inn.st
                .borrow_mut()
                .timers
                .retain(|t| !matches!(&t.owner, crate::TimerOwner::Mob(m) if m.id == o.id));
        }
        Ok(())
    });
    // get_encounter(): the running encounter's name ("" outside one)
    def!("get_encounter", |_l, inn, _a: ()| Ok(
        inn.running_encounter()
    ));
    // get_timers(mob) / get_paused_timers(mob): the names of that mob's quest timers
    def!("get_timers", |l, inn, a: Option<AnyUserData>| {
        let o = a.and_then(|u| u.borrow::<Ent>().ok().map(|e| crate::TimerOwner::Mob(e.r)));
        l.create_sequence_from(o.map(|o| inn.timer_names(&o, false)).unwrap_or_default())
    });
    def!("get_paused_timers", |l, inn, a: Option<AnyUserData>| {
        let o = a.and_then(|u| u.borrow::<Ent>().ok().map(|e| crate::TimerOwner::Mob(e.r)));
        l.create_sequence_from(o.map(|o| inn.timer_names(&o, true)).unwrap_or_default())
    });
    // get_remaining_time(name) / get_timer_duration(name): the running owner's timer, in ms (0 for none)
    def!("get_remaining_time", |_l, inn, a: String| {
        let t = inn
            .running_owner()
            .and_then(|o| inn.timer_of(&a, crate::TimerOwner::Mob(o)));
        Ok(t.map_or(0, |(left, _)| left))
    });
    def!("get_timer_duration", |_l, inn, a: String| {
        let t = inn
            .running_owner()
            .and_then(|o| inn.timer_of(&a, crate::TimerOwner::Mob(o)));
        Ok(t.map_or(0, |(_, interval)| interval))
    });
    // get_item_stat(item_id, identifier): GetItemStatValue
    def!("get_item_stat", |_l, inn, a: (u32, String)| {
        Ok(crate::mob_api::item_stat(&*inn.host, a.0, &a.1))
    });
    // get_spell_resurrection_sickness_check(spell1, spell2): GetSpellResurrectionSicknessCheck
    def!(
        "get_spell_resurrection_sickness_check",
        |_l, inn, a: (u32, u32)| {
            let block = inn
                .host
                .rule("Spells:ResurrectionEffectBlock")
                .and_then(|r| r.parse::<i32>().ok())
                .unwrap_or(2);
            if !inn.host.is_valid_spell(a.0) || !inn.host.is_valid_spell(a.1) {
                return Ok(block);
            }
            Ok(match block {
                1 => -1,
                2 => 2,
                _ => 0,
            })
        }
    );
    def!("has_timer", |_l, inn, a: String| {
        let owner = inn.st.borrow().running.last().and_then(|r| r.owner);
        Ok(inn.st.borrow().timers.iter().any(|t| {
            t.name == a
                && matches!((&t.owner, owner), (crate::TimerOwner::Mob(m), Some(o)) if m.id == o.id)
        }))
    });
    // attack(client_name): QuestManager::attack, the running NPC takes that player (any case) on its hate list
    // when IsAttackAllowed says so, else it says "I am unable to attack NAME." with the name as given
    def!("attack", |_l, inn, a: String| {
        let Some(o) = inn
            .st
            .borrow()
            .running
            .last()
            .and_then(|r| r.owner)
            .filter(|o| o.kind == EntKind::Npc)
        else {
            return Ok(());
        };
        let target = inn.host.entities(EntKind::Client).into_iter().find(|r| {
            inn.host
                .mob(r.id)
                .is_some_and(|i| i.name.eq_ignore_ascii_case(&a))
        });
        let allowed = target.is_some_and(|t| {
            inn.host
                .mob_get(o.id, "IsAttackAllowed", [f64::from(t.id), 0.0])
                .is_some_and(|v| v != 0.0)
        });
        match target {
            Some(t) if allowed => inn.host.act(HostAction::Attack {
                npc: o.id,
                target: t.id,
            }),
            _ => inn
                .host
                .mob_say(o.id, &format!("I am unable to attack {a}."), None),
        }
        Ok(())
    });
    def!("move_to", |_l,
                     inn,
                     a: (
        f32,
        f32,
        f32,
        Option<f32>,
        Option<bool>
    )| {
        // QuestManager::moveto: the owner NPC walks there (NPC::MoveTo)
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::MoveTo {
                    pos: [a.0, a.1, a.2, a.3.unwrap_or(0.0)],
                    save_guard: a.4.unwrap_or(false),
                },
            });
        }
        Ok(())
    });
    Ok(())
}
