//! Filling an event's argument table.

use super::*;

impl Inner {
    pub(super) fn ent(&self, lua: &Lua, r: EntRef) -> mlua::Result<mlua::AnyUserData> {
        lua.create_userdata(bindings::Ent {
            r,
            host: self.host.clone(),
        })
    }

    pub(super) fn fill_npc_args(&self, lua: &Lua, t: &Table, a: &NpcArgs) -> mlua::Result<()> {
        t.set("self", self.ent(lua, EntRef::npc(a.npc))?)?;
        match a.event {
            Event::Say | Event::ProximitySay | Event::AggroSay => {
                t.set(
                    "other",
                    self.ent(
                        lua,
                        a.init.unwrap_or(EntRef {
                            id: 0,
                            kind: EntKind::Client,
                        }),
                    )?,
                )?;
                t.set("message", a.data)?;
                t.set("language", a.extra_data)?;
            }
            Event::Death | Event::DeathComplete => self.fill_death_args(lua, t, a)?,
            // the zone controller NPC hears the zone events (handle_npc_death, handle_npc_spawn_zone,
            // handle_npc_despawn_zone and handle_npc_loot_zone)
            Event::DeathZone => self.fill_death_args(lua, t, a)?,
            Event::SpawnZone | Event::DespawnZone => {
                t.set(
                    "other",
                    self.ent(
                        lua,
                        a.init.unwrap_or(EntRef {
                            id: 0,
                            kind: EntKind::Null,
                        }),
                    )?,
                )?;
            }
            Event::LootZone => {
                t.set(
                    "other",
                    self.ent(
                        lua,
                        a.init.unwrap_or(EntRef {
                            id: 0,
                            kind: EntKind::Null,
                        }),
                    )?,
                )?;
                let (item, corpse) = self.player_extra.borrow().clone();
                if let Some(it) = item {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
                if let Some(c) = corpse {
                    t.set("corpse", self.ent(lua, c)?)?;
                }
            }
            // handle_npc_loot_added
            Event::LootAdded => {
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set(
                        "item",
                        lua.create_userdata(item_api::Item {
                            id: it.id,
                            host: Some(self.host.clone()),
                        })?,
                    )?;
                    t.set("item_id", it.id)?;
                    t.set("item_name", it.name.clone())?;
                    t.set("item_charges", it.charges)?;
                    let augs = self.loot_augments.get();
                    for (k, n) in [
                        "augment_one",
                        "augment_two",
                        "augment_three",
                        "augment_four",
                        "augment_five",
                        "augment_six",
                    ]
                    .into_iter()
                    .zip(augs)
                    {
                        t.set(k, n)?;
                    }
                }
            }
            // handle_npc_entity_variable / handle_player_entity_variable: "name\x1fvalue" for a set or a delete,
            // "name\x1fold\x1fnew" for an update
            Event::EntityVariableSet
            | Event::EntityVariableDelete
            | Event::EntityVariableUpdate => {
                let p: Vec<&str> = a.data.split('\0').collect();
                set_entity_variable_args(t, &p)?;
            }
            Event::Timer => t.set("timer", a.data)?,
            // handle_npc_timer_pause_resume_start: "name duration"
            Event::TimerStart | Event::TimerPause | Event::TimerResume => {
                let mut parts = a.data.split_whitespace();
                t.set("timer", parts.next().unwrap_or(""))?;
                t.set(
                    "duration",
                    parts
                        .next()
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(0),
                )?;
            }
            Event::TimerStop => t.set("timer", a.data)?,
            Event::Trade => {
                let other = a.init.unwrap_or(EntRef {
                    id: 0,
                    kind: EntKind::Client,
                });
                t.set("other", self.ent(lua, other)?)?;
                if let Some(tr) = a.trade {
                    let trade = lua.create_table()?;
                    // FinishTrade's item_list: the 4 trade slots in order (null where empty), then
                    // every non-null one again (item5 on), as the C++ builds it
                    let slot = |i: usize, it: &Option<ItemInfo>| api::ItemInst {
                        info: it.clone(),
                        trade_slot: Some(i as u8),
                        ..Default::default()
                    };
                    let mut n = 0;
                    for (i, it) in tr.items.iter().enumerate() {
                        n += 1;
                        trade.set(format!("item{n}"), lua.create_userdata(slot(i, it))?)?;
                    }
                    for (i, it) in tr.items.iter().enumerate() {
                        if it.is_some() {
                            n += 1;
                            trade.set(format!("item{n}"), lua.create_userdata(slot(i, it))?)?;
                        }
                    }
                    // LuaParser::AddVar / LuaParser::GetVar of "platinum.<id>" ...: the coin of the trade itself
                    trade.set("platinum", tr.platinum)?;
                    trade.set("gold", tr.gold)?;
                    trade.set("silver", tr.silver)?;
                    trade.set("copper", tr.copper)?;
                    trade.set("self", self.ent(lua, EntRef::npc(a.npc))?)?;
                    trade.set("other", self.ent(lua, other)?)?;
                    t.set("trade", trade)?;
                } else {
                    // handle_bot_trade: the items of the bot's trade (null slots kept), the coin 0
                    let trade = lua.create_table()?;
                    for (i, it) in self.bot_items.borrow().iter().enumerate() {
                        let inst = api::ItemInst {
                            info: it.clone(),
                            trade_slot: Some(i as u8),
                            ..Default::default()
                        };
                        trade.set(format!("item{}", i + 1), lua.create_userdata(inst)?)?;
                    }
                    for coin in ["platinum", "gold", "silver", "copper"] {
                        trade.set(coin, 0)?;
                    }
                    t.set("trade", trade)?;
                }
            }
            // handle_bot_equip_item
            Event::EquipItemBot | Event::UnequipItemBot => {
                let mut f = a.data.split_whitespace();
                let mut next = || f.next().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                t.set("item_id", a.extra_data)?;
                t.set("item_quantity", next())?;
                t.set("slot_id", next())?;
                if let Some(Some(i)) = self.bot_items.borrow().first() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(i.clone()))?)?;
                }
            }
            Event::DamageGiven | Event::DamageTaken => {
                set_damage_args(t, a.data)?;
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
            }
            // EVENT_TARGET_CHANGE of an NPC (`EventMob`): the new target (nobody: null)
            Event::Attack | Event::Aggro | Event::Slay | Event::NpcSlay | Event::TargetChange => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
            }
            Event::Combat | Event::HateList => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
                t.set("joined", matches!(a.data.trim(), "1" | "true"))?;
            }
            Event::Payload => set_payload_args(t, a.data)?,
            Event::EnterArea | Event::LeaveArea => set_area_args(t, a.data)?,
            // handle_npc_single_mob: the charmer (or the owner it is freed from)
            Event::KilledMerit
            | Event::Enter
            | Event::Exit
            | Event::CharmStart
            | Event::CharmEnd
            // handle_npc_task_accepted: the client that took it
            | Event::TaskAccepted => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
            }
            Event::WaypointArrive | Event::WaypointDepart => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
                t.set("wp", a.data.trim().parse::<i32>().unwrap_or(-1))?;
            }
            Event::Signal => t.set("signal", a.data.trim().parse::<i32>().unwrap_or(0))?,
            // handle_bot_level_up / handle_bot_level_down
            Event::LevelUp => t.set("levels_gained", a.data.trim().parse::<i32>().unwrap_or(0))?,
            Event::LevelDown => t.set("levels_lost", a.data.trim().parse::<i32>().unwrap_or(0))?,
            Event::Hp => {
                let v = a.data.trim().parse::<i32>().unwrap_or(0);
                if a.extra_data == 1 {
                    t.set("hp_event", -1)?;
                    t.set("inc_hp_event", v)?;
                } else {
                    t.set("hp_event", v)?;
                    t.set("inc_hp_event", -1)?;
                }
            }
            Event::PopupResponse => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
                t.set("popup_id", a.data.trim().parse::<i64>().unwrap_or(0))?;
            }
            Event::SpellBlocked => self.set_spell_blocked_args(lua, t, a.data)?,
            Event::CastOn | Event::Cast | Event::CastBegin => {
                // "spell_id caster_id caster_level target_id"
                let f: Vec<u32> = a
                    .data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                let spell = bindings::Spell {
                    id: n(0),
                    valid: self.host.is_valid_spell(n(0)),
                };
                t.set("spell", lua.create_userdata(spell)?)?;
                t.set("caster_id", n(1))?;
                t.set("caster_level", n(2))?;
                t.set("target_id", n(3))?;
                // handle_npc_cast: the spell target Mob rides as the one extra pointer
                if let [target] = a.extra_pointers {
                    t.set("target", self.ent(lua, *target)?)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// handle_npc_spell_blocked / handle_player_spell_blocked: "blocking_spell_id cast_spell_id". Kept C++ bug:
    /// `cast_spell` is read from the first field too, so it is the blocking spell.
    fn set_spell_blocked_args(&self, lua: &Lua, t: &Table, data: &str) -> mlua::Result<()> {
        let f: Vec<u32> = data
            .split_whitespace()
            .map(|s| s.parse().unwrap_or(0))
            .collect();
        let n = |i: usize| f.get(i).copied().unwrap_or(0);
        t.set("blocking_spell_id", n(0))?;
        t.set("cast_spell_id", n(1))?;
        let spell = |id: u32| bindings::Spell {
            id,
            valid: self.host.is_valid_spell(id),
        };
        t.set("blocking_spell", lua.create_userdata(spell(n(0)))?)?;
        t.set("cast_spell", lua.create_userdata(spell(n(0)))?)
    }

    /// `handle_npc_death`: `data` is "killer_id damage spell_id skill_id killed_entity_id combat_start
    /// combat_end damage_received healing_received" (unparsable/missing fields are 0, like Strings::To*).
    fn fill_death_args(&self, lua: &Lua, t: &Table, a: &NpcArgs) -> mlua::Result<()> {
        let f: Vec<i64> = a
            .data
            .split_whitespace()
            .map(|s| s.parse().unwrap_or(0))
            .collect();
        let n = |i: usize| f.get(i).copied().unwrap_or(0);
        let other = a.init.unwrap_or(EntRef {
            id: 0,
            kind: EntKind::Null,
        });
        t.set("other", self.ent(lua, other)?)?;
        t.set("killer_id", n(0) as i32)?;
        t.set("damage", n(1) as i32)?;
        let spell_id = n(2) as u32;
        let spell = bindings::Spell {
            id: spell_id,
            valid: self.host.is_valid_spell(spell_id),
        };
        t.set("spell", lua.create_userdata(spell)?)?;
        t.set("skill_id", n(3) as i32)?;
        t.set("killed_entity_id", n(4) as u32)?;
        t.set("combat_start_time", n(5) as u32)?;
        t.set("combat_end_time", n(6) as u32)?;
        t.set("damage_received", n(7))?;
        t.set("healing_received", n(8))?;
        if let Some(c) = a.extra_pointers.first() {
            t.set("corpse", self.ent(lua, *c)?)?;
        }
        if let Some(k) = a.extra_pointers.get(1) {
            t.set("killed", self.ent(lua, *k)?)?;
        }
        if a.event == Event::TaskAccepted {
            let tid: i32 = a.data.trim().parse().unwrap_or(0);
            t.set("task_id", tid)?;
        }
        Ok(())
    }

    // ---- player ----------------------------------------------------------------------------------

    pub(super) fn fill_player_args(
        &self,
        lua: &Lua,
        t: &Table,
        event: Event,
        client: u32,
        data: &str,
    ) -> mlua::Result<()> {
        t.set("self", self.ent(lua, EntRef::client(client))?)?;
        match event {
            // EVENT_SAY of a player: the text (the language is not passed here)
            Event::Say => {
                t.set("message", data)?;
                t.set("language", 0)?;
            }
            // handle_npc_entity_variable / handle_player_entity_variable: "name\x1fvalue" for a set or a delete,
            // "name\x1fold\x1fnew" for an update
            Event::EntityVariableSet
            | Event::EntityVariableDelete
            | Event::EntityVariableUpdate => {
                let p: Vec<&str> = data.split('\0').collect();
                set_entity_variable_args(t, &p)?;
            }
            Event::Timer => t.set("timer", data)?,
            Event::TimerStart | Event::TimerPause | Event::TimerResume => {
                let mut parts = data.split_whitespace();
                t.set("timer", parts.next().unwrap_or(""))?;
                t.set(
                    "duration",
                    parts
                        .next()
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(0),
                )?;
            }
            Event::TimerStop => t.set("timer", data)?,
            Event::ClickDoor => {
                let id = self.player_extra.borrow().1.map_or(0, |e| e.id);
                t.set(
                    "door",
                    lua.create_userdata(crate::data_api::Door::new(self.host.clone(), id))?,
                )?;
            }
            // handle_player_merchant_open: the merchant
            Event::MerchantOpen => {
                if let Some(m) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, m)?)?;
                }
            }
            Event::DamageGiven | Event::DamageTaken => {
                set_damage_args(t, data)?;
                if let Some(c) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, c)?)?;
                }
            }
            // handle_player_click_object: the object (its drop id is the data)
            Event::ClickObject => {
                let id = data.trim().parse::<u32>().unwrap_or(0);
                t.set("object", object_api::object(lua, &self.host, id)?)?;
            }
            // handle_player_death: the killer, its id, the damage, spell and skill, and the combat
            // record fields
            Event::Death | Event::DeathComplete => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                let other = self.player_extra.borrow().1.unwrap_or(EntRef::null());
                t.set("other", self.ent(lua, other)?)?;
                t.set("killer_id", n(0) as u32)?;
                t.set("damage", n(1) as i32)?;
                let spell_id = n(2) as u32;
                let spell = bindings::Spell {
                    id: spell_id,
                    valid: self.host.is_valid_spell(spell_id),
                };
                t.set("spell", lua.create_userdata(spell)?)?;
                t.set("skill", n(3) as i32)?;
                t.set("killed_entity_id", n(4) as u32)?;
                t.set("combat_start_time", n(5) as u32)?;
                t.set("combat_end_time", n(6) as u32)?;
                t.set("damage_received", n(7))?;
                t.set("healing_received", n(8))?;
            }
            // handle_player_discover_item: `item`, the item data of the discovered id (an Item of id 0 when there is none)
            Event::DiscoverItem => {
                let id = self.player_extra.borrow().0.as_ref().map_or(0, |i| i.id);
                t.set(
                    "item",
                    lua.create_userdata(item_api::Item {
                        id,
                        host: Some(self.host.clone()),
                    })?,
                )?;
            }
            Event::TargetChange => {
                let other = self.player_extra.borrow().1.unwrap_or(EntRef::null());
                t.set("other", self.ent(lua, other)?)?;
            }
            // handle_player_drop_item (the data is the slot) and handle_player_destroy_item
            Event::DropItem
            | Event::DestroyItem
            | Event::DropItemClient
            | Event::DestroyItemClient => {
                let drop = matches!(event, Event::DropItem | Event::DropItemClient);
                if drop {
                    t.set("slot_id", data.trim().parse::<i64>().unwrap_or(0))?;
                }
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set("quantity", if it.stackable { it.charges } else { 1 })?;
                    t.set("item_id", it.id)?;
                    t.set("item_name", it.name.clone())?;
                    if drop {
                        let spell = match self.host.item_field(it.id, "Click_Effect") {
                            Some(ItemVal::Int(n)) => n,
                            _ => 0,
                        };
                        t.set("spell_id", spell)?;
                        t.set(
                            "item",
                            lua.create_userdata(item_api::Item {
                                id: it.id,
                                host: Some(self.host.clone()),
                            })?,
                        )?;
                    } else {
                        t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                    }
                }
            }
            // handle_player_use_skill: "skill_id skill_level"
            Event::UseSkill => {
                let mut p = data.split_whitespace();
                t.set(
                    "skill_id",
                    p.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0),
                )?;
                t.set(
                    "skill_level",
                    p.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0),
                )?;
            }
            Event::DuelWin | Event::DuelLose => {
                if let Some(c) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, c)?)?;
                }
            }
            Event::Loot => {
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
                if let Some(c) = self.player_extra.borrow().1 {
                    t.set("corpse", self.ent(lua, c)?)?;
                }
            }
            Event::Signal => t.set("signal", data.trim().parse::<i32>().unwrap_or(0))?,
            // handle_player_item_click: the slot (the data) and the item the click is about
            Event::ItemClickClient | Event::ItemClickCastClient => {
                t.set("slot_id", data.trim().parse::<i64>().unwrap_or(0))?;
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    let spell = match self.host.item_field(it.id, "Click_Effect") {
                        Some(ItemVal::Int(n)) => n,
                        _ => 0,
                    };
                    t.set("item_id", it.id)?;
                    t.set("item_name", it.name.clone())?;
                    t.set("spell_id", spell)?;
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
            }
            // handle_player_alt_currency_merchant: "currency npc merchant item cost"
            Event::AltCurrencyMerchantBuy | Event::AltCurrencyMerchantSell => {
                let f = int_fields(data);
                for (i, k) in [
                    "currency_id",
                    "npc_id",
                    "merchant_id",
                    "item_id",
                    "item_cost",
                ]
                .into_iter()
                .enumerate()
                {
                    t.set(k, f.get(i).copied().unwrap_or(0))?;
                }
            }
            // handle_player_merchant: "npc merchant item quantity cost"
            Event::MerchantBuy | Event::MerchantSell => {
                let f = int_fields(data);
                for (i, k) in [
                    "npc_id",
                    "merchant_id",
                    "item_id",
                    "item_quantity",
                    "item_cost",
                ]
                .into_iter()
                .enumerate()
                {
                    t.set(k, f.get(i).copied().unwrap_or(0))?;
                }
            }
            // handle_player_merchant_presell: "slot item type", then the merchant and the item
            Event::MerchantPresell => {
                let f = int_fields(data);
                for (i, k) in ["slot_id", "item_id", "item_type"].into_iter().enumerate() {
                    t.set(k, f.get(i).copied().unwrap_or(0))?;
                }
                let (it, m) = self.player_extra.borrow().clone();
                if let (Some(it), Some(m)) = (it, m) {
                    t.set("other", self.ent(lua, m)?)?;
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
            }
            // handle_player_augment_insert / _remove: "item_id item_slot augment_id augment_slot [destroyed]"
            Event::AugmentInsertClient | Event::AugmentRemoveClient => {
                let items = self.extra_items.borrow().clone();
                let f = int_fields(data);
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                if let [item, aug] = items.as_slice() {
                    t.set(
                        "item",
                        lua.create_userdata(api::ItemInst::new(item.clone()))?,
                    )?;
                    t.set(
                        "augment",
                        lua.create_userdata(api::ItemInst::new(aug.clone()))?,
                    )?;
                }
                t.set("item_id", n(0))?;
                t.set("item_slot", n(1))?;
                t.set("augment_id", n(2))?;
                t.set("augment_slot", n(3))?;
                if event == Event::AugmentRemoveClient {
                    t.set("destroyed", n(4) != 0)?;
                }
            }
            Event::TaskAccepted | Event::TaskFail => {
                let tid: i32 = data.trim().parse().unwrap_or(0);
                t.set("task_id", tid)?;
            }
            Event::TaskStageComplete => {
                let mut parts = data.split_whitespace();
                let tid: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let aid: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                t.set("task_id", tid)?;
                t.set("activity_id", aid)?;
            }
            Event::TaskUpdate | Event::TaskComplete | Event::TaskBeforeUpdate => {
                let mut parts = data.split_whitespace();
                let count: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let aid: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let tid: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                t.set("count", count)?;
                t.set("activity_id", aid)?;
                t.set("task_id", tid)?;
            }
            Event::AaBuy => {
                let mut parts = data.split_whitespace();
                let mut next = || {
                    parts
                        .next()
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0)
                };
                t.set("aa_cost", next())?;
                t.set("aa_id", next())?;
                t.set("aa_previous_id", next())?;
                t.set("aa_next_id", next())?;
            }
            Event::AaGain => t.set("aa_gained", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::AaLoss => t.set("aa_lost", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::AaExpGain => t.set("aa_exp_gained", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::PopupResponse => t.set("popup_id", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::EnvironmentalDamage => {
                let mut parts = data.split_whitespace();
                let mut next = || {
                    parts
                        .next()
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0)
                };
                t.set("env_damage", next())?;
                t.set("env_damage_type", next())?;
                t.set("env_final_damage", next())?;
            }
            // handle_player_read_item: the data is "text_file", a \u{1}, "can_cast can_scribe slot target type",
            // a \u{1} and the book text; the item id is the extra data, the item the extra pointer
            Event::ReadItem => {
                let mut parts = data.splitn(3, '\u{1}');
                t.set("text_file", parts.next().unwrap_or(""))?;
                t.set("item_id", self.player_ed.get())?;
                if let (Some(nums), Some(text)) = (parts.next(), parts.next()) {
                    let f: Vec<i64> = nums
                        .split_whitespace()
                        .map(|s| s.parse().unwrap_or(0))
                        .collect();
                    let n = |i: usize| f.get(i).copied().unwrap_or(0);
                    t.set("book_text", text)?;
                    t.set("can_cast", n(0) != 0)?;
                    t.set("can_scribe", n(1) != 0)?;
                    t.set("slot_id", n(2))?;
                    t.set("target_id", n(3))?;
                    t.set("type", n(4))?;
                    let item = self.player_extra.borrow().0.clone();
                    t.set(
                        "item",
                        lua.create_userdata(
                            item.map_or_else(api::ItemInst::default, api::ItemInst::new),
                        )?,
                    )?;
                }
            }
            Event::Payload => set_payload_args(t, data)?,
            Event::EnterArea | Event::LeaveArea => set_area_args(t, data)?,
            Event::UnhandledOpcode => packet_api::set_event_args(lua, t, data)?,
            // handle_player_command: the first word without its '#', and the others by position (an empty one
            // leaves a hole)
            Event::Command => {
                let mut words = data.split_whitespace();
                let first = words.next().unwrap_or("");
                t.set("command", first.chars().skip(1).collect::<String>())?;
                let args = lua.create_table()?;
                for (i, w) in words.enumerate() {
                    args.set(i + 1, w)?;
                }
                t.set("args", args)?;
            }
            // handle_player_bot_command: the first word without its '^', the others by position
            Event::BotCommand => {
                let mut words = data.split_whitespace();
                let first = words.next().unwrap_or("");
                t.set("bot_command", first.chars().skip(1).collect::<String>())?;
                let args = lua.create_table()?;
                for (i, w) in words.enumerate() {
                    args.set(i + 1, w)?;
                }
                t.set("args", args)?;
            }
            // handle_player_bot_create: "name id race class gender"
            Event::BotCreate => {
                let mut w = data.split_whitespace();
                t.set("bot_name", w.next().unwrap_or(""))?;
                for k in ["bot_id", "bot_race", "bot_class", "bot_gender"] {
                    t.set(k, w.next().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0))?;
                }
            }
            Event::GmCommand => t.set("message", data)?,
            // handle_player_crystal_gain_loss: "ebon radiant is_reclaim"
            Event::CrystalGain | Event::CrystalLoss => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("ebon_amount", n(0))?;
                t.set("radiant_amount", n(1))?;
                t.set("is_reclaim", n(2) != 0)?;
            }
            // handle_player_alt_currency_gain_loss: "currency_id amount total"
            Event::AltCurrencyGain | Event::AltCurrencyLoss => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("currency_id", n(0))?;
                t.set("amount", n(1))?;
                t.set("total", n(2))?;
            }
            // handle_player_respawn: the option, and whether it was the resurrect one (the extra data)
            Event::Respawn => {
                t.set("option", data.trim().parse::<i64>().unwrap_or(0))?;
                t.set("resurrect", self.player_ed.get() != 0)?;
            }
            Event::LdonPointsGain | Event::LdonPointsLoss => {
                let mut parts = data.split_whitespace();
                let mut next = || {
                    parts
                        .next()
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0)
                };
                t.set("theme_id", next())?;
                t.set("points", next())?;
            }
            Event::Inspect => {
                if let Some(o) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, o)?)?;
                }
            }
            // handle_player_equip_item: "quantity slot" and the item id as extra data
            Event::EquipItemClient | Event::UnequipItemClient => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("item_id", self.player_ed.get())?;
                t.set("item_quantity", n(0))?;
                t.set("slot_id", n(1))?;
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
            }
            // handle_player_connect: "last login, seconds since it, first login"
            Event::Connect => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("last_login", n(0))?;
                t.set("seconds_since_last_login", n(1))?;
                t.set("is_first_login", n(2) != 0)?;
            }
            // handle_player_skill_up / handle_player_language_skill_up
            Event::SkillUp | Event::LanguageSkillUp => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("skill_id", n(0))?;
                t.set("skill_value", n(1))?;
                t.set("skill_max", n(2))?;
                if event == Event::SkillUp {
                    t.set("is_tradeskill", n(3))?;
                }
            }
            // handle_player_consider: the entity id and the mob
            Event::Consider => {
                t.set("entity_id", data.trim().parse::<i64>().unwrap_or(0))?;
                if let Some(o) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, o)?)?;
                }
            }
            // handle_player_level_up / _level_down / _exp_gain: the number in the data
            Event::LevelUp => t.set("levels_gained", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::LevelDown => t.set("levels_lost", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::ExpGain => t.set("exp_gained", data.trim().parse::<i64>().unwrap_or(0))?,
            // handle_player_memorize_scribe_spell: "slot spell_id"
            Event::MemorizeSpell
            | Event::UnmemorizeSpell
            | Event::ScribeSpell
            | Event::UnscribeSpell => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("slot_id", n(0))?;
                t.set("spell_id", n(1))?;
                let sid = n(1) as u32;
                t.set(
                    "spell",
                    lua.create_userdata(bindings::Spell {
                        id: sid,
                        valid: self.host.is_valid_spell(sid),
                    })?,
                )?;
            }
            // handle_player_zone: "from zone, instance, version, to zone, instance, version"
            Event::Zone => {
                let f: Vec<i32> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                for (i, k) in [
                    "from_zone_id",
                    "from_instance_id",
                    "from_instance_version",
                    "zone_id",
                    "instance_id",
                    "instance_version",
                ]
                .into_iter()
                .enumerate()
                {
                    t.set(k, n(i))?;
                }
            }
            Event::SpellBlocked => self.set_spell_blocked_args(lua, t, data)?,
            // handle_player_cast: "spell_id caster_id caster_level target_id" and the target mob
            Event::Cast | Event::CastBegin | Event::CastOn => {
                let f: Vec<u32> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                let spell = bindings::Spell {
                    id: n(0),
                    valid: self.host.is_valid_spell(n(0)),
                };
                t.set("spell", lua.create_userdata(spell)?)?;
                t.set("caster_id", n(1))?;
                t.set("caster_level", n(2))?;
                t.set("target_id", n(3))?;
                if let Some(o) = self.player_extra.borrow().1 {
                    t.set("target", self.ent(lua, o)?)?;
                }
            }
            // handle_player_pick_up / handle_player_fish_forage_success: the item
            Event::PlayerPickup | Event::FishSuccess | Event::ForageSuccess => {
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
            }
            // handle_player_quest_combine: the container slot the client combined in
            Event::Combine => t.set("container_slot", data.trim().parse::<i32>().unwrap_or(0))?,
            // handle_player_combine: the recipe
            Event::CombineSuccess | Event::CombineFailure => {
                t.set("recipe_id", self.player_ed.get())?;
                t.set("recipe_name", data)?;
            }
            // handle_player_combine_validate: "check_zone <zone>" / "check_tradeskill <skill>"
            Event::CombineValidate => {
                let mut parts = data.split_whitespace();
                let kind = parts.next().unwrap_or("");
                let n: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                t.set("recipe_id", self.player_ed.get())?;
                t.set("validate_type", kind)?;
                t.set("zone_id", if kind == "check_zone" { n } else { -1 })?;
                t.set(
                    "tradeskill_id",
                    if kind == "check_tradeskill" { n } else { -1 },
                )?;
            }
            _ => {}
        }
        Ok(())
    }
}
