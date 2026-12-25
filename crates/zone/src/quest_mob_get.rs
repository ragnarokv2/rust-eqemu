//! The table-driven script reads and writes of one mob (`QuestHost::mob_get`, `MobOp::Set`: the
//! rows of eq-quest-lua `get_api.rs`, keyed by the Lua name), `Mob::TryMoveAlong` and
//! `NPC::SetNPCFactionID`.

use std::sync::Arc;

use eq_map::{BEST_Z_INVALID, Vec3};

use eq_rof2::ops::OP_SkillUpdate;

use crate::Server;

/// A script number: the flags are 0 / 1
trait Num {
    fn num(self) -> f64;
}
macro_rules! num {
    ($($t:ty),*) => {$(impl Num for $t { fn num(self) -> f64 { self as f64 } })*};
}
num!(u8, u16, u32, i16, i32, i64, usize, f32, f64);
impl Num for bool {
    fn num(self) -> f64 {
        f64::from(u8::from(self))
    }
}
fn b<T: Num>(v: T) -> f64 {
    v.num()
}

/// `FastMath::lut_sin` / `lut_cos`: the heading (512 per circle) as a float, computed in double
fn lut(i: i32, cos: bool) -> f32 {
    let a = f64::from(i & 0x1ff) * std::f64::consts::PI * 2.0 / 512.0;
    (if cos { a.cos() } else { a.sin() }) as f32
}

impl Server {
    /// `Mob::TryMoveAlong(distance, angle, send)` of an NPC (a client's movement is its own): the new spot
    /// `distance` along `angle` from the heading, on the map's ground, stopped by a wall, then `Teleport`.
    pub(crate) fn quest_try_move_along(&mut self, id: u16, distance: f32, angle: f32) {
        let Some(zone) = self.zone.as_mut() else {
            return;
        };
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let angle = crate::movement::fix_heading_misc(angle + n.position[3]);
        let here = Vec3::new(n.position[0], n.position[1], n.position[2]);
        let mut new = here;
        new.x += distance * lut(angle as i32, false);
        new.y += distance * lut(angle as i32, true);
        new.z += n.z_offset();
        let sp = &mut zone.spawns;
        if let Some(map) = sp.map.as_ref() {
            let z = map.find_closest_z(&new, None);
            if z != BEST_Z_INVALID {
                new.z = z;
            }
            let mut hit = Vec3::ZERO;
            if map.line_intersects_zone(here, new, 0.0, Some(&mut hit)) {
                new = hit;
            }
        }
        let mut out = vec![];
        let ctx = crate::movement::Ctx {
            map: sp.map.as_ref(),
            water: sp.water.as_ref(),
            pathing: sp.pathing.as_mut(),
            rules: &self.rules,
            frame_time: sp.frame_time,
            now: crate::timer::current_time64(),
            out: &mut out,
        };
        new.z = crate::movement::get_fixed_z(&ctx, n, new, 5);
        let h = n.position[3];
        crate::movement::teleport(n, new.x, new.y, new.z, h);
    }

    /// `NPC::SetNPCFactionID`: the NPC's own copy of its type takes the id (every faction read goes through it)
    pub(crate) fn quest_set_npc_faction(&mut self, id: u16, faction: i32) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            Arc::make_mut(&mut n.npc_type).combat.faction = faction;
        }
    }

    /// `QuestHost::mob_get`
    /// Apart so that the getter's debug frame does not carry another `Mob`.
    #[inline(never)]
    fn calc_atk(&self, id: u16) -> Option<f64> {
        let m = self.fighter(id)?;
        Some(f64::from(m.atk + m.spellbonuses.atk + m.aabonuses.atk))
    }

    /// ClientTaskState::ActiveSpeakTask / ActiveSpeakActivity: FindTask with a SpeakWith filter of the NPC
    /// and METHODQUEST (CanUpdate's checks), the first (task, activity) of the client's active tasks
    pub(crate) fn active_speak(&self, client: u16, npc: u16, task_id: u32) -> Option<(u32, usize)> {
        use crate::tasks::{
            ActivityState, TaskActivityType, is_in_match_list_partial, is_in_match_list_u32,
        };
        let n = self.entity.npcs.get(&npc)?;
        let c = self.entity.clients.get(&client)?;
        let name = String::from_utf8_lossy(&n.name)
            .trim_end_matches(' ')
            .to_string();
        let clean = self.mob_clean_name(npc);
        let (zone_id, version) = self.zone.as_ref().map_or((0, 0), |z| {
            (z.zone_id as i32, i32::from(z.instance_version))
        });
        let proximity = self.rules.b("TaskSystem:EnableTaskProximity");
        let p = c.position;
        for ti in c.tasks.all_active_tasks() {
            let Some(task) = self.tasks.get_task(ti.task_id) else {
                continue;
            };
            if task_id != 0 && ti.task_id != task_id {
                continue;
            }
            for (act_id, act) in task.activities.iter().enumerate() {
                // a quest goal_method matches the filter's METHODQUEST
                if ti.activity[act_id].activity_state != ActivityState::Active
                    || act.activity_type != TaskActivityType::SpeakWith
                    || act.dz_switch_id != 0
                    || !act.check_zone(zone_id, version)
                    || (act.has_area
                        && proximity
                        && (p[0] < act.min_x
                            || p[0] > act.max_x
                            || p[1] < act.min_y
                            || p[1] > act.max_y
                            || p[2] < act.min_z
                            || p[2] > act.max_z))
                    || (!act.npc_match_list.is_empty()
                        && !is_in_match_list_partial(&act.npc_match_list, &name)
                        && !is_in_match_list_partial(&act.npc_match_list, &clean)
                        && !is_in_match_list_u32(&act.npc_match_list, n.npc_type.npc_id))
                {
                    continue;
                }
                return Some((ti.task_id, act_id));
            }
        }
        None
    }

    /// QuestManager::collectitems: the general and general bag slots holding the item
    pub(crate) fn collect_item_slots(&self, id: u16, item_id: u32) -> Vec<i16> {
        use crate::inventory_profile::{invbag, invslot};
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
            .chain(invbag::GENERAL_BAGS_BEGIN..=invbag::GENERAL_BAGS_END)
            .filter(|&s| c.items.inv.get(s).is_some_and(|i| i.id() == item_id))
            .collect()
    }

    /// The `eq.*` reads of a client the quest functions need (kept out of `quest_mob_get`, whose frame is
    /// already deep on a test thread's stack)
    #[inline(never)]
    fn quest_mob_get_eq(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        // eq.active_speak_task / active_speak_activity(task): the client's task (0) or activity (-1) to speak
        // with the NPC (args[0])
        if key == "ActiveSpeakTask" || key == "ActiveSpeakActivity" {
            let npc = args[0] as u16;
            if key == "ActiveSpeakTask" {
                return Some(f64::from(self.active_speak(id, npc, 0).map_or(0, |t| t.0)));
            }
            let task = args[1] as i64;
            return Some(if task <= 0 {
                -1.0
            } else {
                self.active_speak(id, npc, task as u32)
                    .map_or(-1.0, |t| t.1 as f64)
            });
        }
        // eq.get_dz_task_id / end_dz_task: the id of the dynamic zone this zone is (0: none)
        if key == "DzHereId" {
            return Some(f64::from(self.dz_here().map_or(0, |d| d.id)));
        }
        // eq.collect_items: QuestManager::collectitems' count, read before any removal
        if key == "CollectItemsCount" {
            let c = self.entity.clients.get(&id)?;
            let n: i64 = self
                .collect_item_slots(id, args[0] as u32)
                .iter()
                .filter_map(|&s| c.items.inv.get(s))
                .map(|i| {
                    if i.is_stackable() {
                        i64::from(i.charges)
                    } else {
                        1
                    }
                })
                .sum();
            return Some(n as f64);
        }
        // eq.train_discs: the count Client::LearnDisciplines(min, max) returns, read before it runs.
        // shortcut: the Spells:EnableSpellGlobals / EnableSpellBuckets gates are async and not counted
        if key == "LearnDisciplinesCount" {
            let c = self.entity.clients.get(&id)?;
            let vals = { c.pp.disciplines.values };
            let free = vals.iter().filter(|&&v| !self.spells.is_valid(v)).count();
            let n = self
                .learnable_disciplines(id, args[0] as i64 as u8, args[1] as i64 as u8)
                .len();
            return Some(n.min(free) as f64);
        }
        None
    }

    pub(crate) fn quest_mob_get(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        // Entity::IsMerc, and the reads of Lua_Merc
        if key == "IsMerc" {
            return Some(f64::from(u8::from(
                self.entity.npcs.get(&id).is_some_and(|n| n.merc.is_some()),
            )));
        }
        if crate::quest_merc::KEYS.contains(&key) {
            return self.quest_merc_get(id, key, args);
        }
        // Bot::GetBaseSTR ... GetBaseCHA: `_baseSTR` and the rest (what `Save` writes)
        if let Some(b) = self.entity.npcs.get(&id).and_then(|n| n.bot.as_deref()) {
            let base = match key {
                "GetBaseSTR" => Some(b.base.str_),
                "GetBaseSTA" => Some(b.base.sta),
                "GetBaseAGI" => Some(b.base.agi),
                "GetBaseDEX" => Some(b.base.dex),
                "GetBaseINT" => Some(b.base.int_),
                "GetBaseWIS" => Some(b.base.wis),
                "GetBaseCHA" => Some(b.base.cha),
                _ => None,
            };
            if let Some(v) = base {
                return Some(f64::from(v));
            }
        }
        // Lua_Bot::GetSpellRecastTimer / GetDisciplineReuseTimer / GetItemReuseTimer: the time left, in ms
        if key == "BotTimerRemaining" && self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some())
        {
            return Some(f64::from(self.lua_timer_remaining(
                id,
                crate::bot::lua_ops::TimerKind::from_code(args[0] as u8),
                args[1] as u32,
            )));
        }
        // Lua_Bot::ReloadBotSpells' answer: `AI_AddBotSpells` is true when the bot's spell list was found (the reload
        // itself runs after the script, so this is the list the bot holds)
        if key == "BotHasSpellList"
            && let Some(b) = self.entity.npcs.get(&id).and_then(|n| n.bot.as_deref())
        {
            return Some(f64::from(u8::from(b.spell_ai.lists.is_some())));
        }
        // Lua_Bot::ReloadBotDataBuckets / ReloadBotOwnerDataBuckets: `Mob::LoadDataBucketsCache` is true for a bot with
        // an id (the zone keeps no cache in front of the table, so there is nothing to reload); the owner's also needs an owner
        if matches!(key, "ReloadBotDataBuckets" | "ReloadBotOwnerDataBuckets")
            && let Some(b) = self.entity.npcs.get(&id).and_then(|n| n.bot.as_deref())
        {
            let owned = b
                .owner
                .is_some_and(|o| self.entity.clients.contains_key(&o));
            return Some(f64::from(u8::from(
                b.bot_id != 0 && (key == "ReloadBotDataBuckets" || owned),
            )));
        }
        // Bot::GetRawItemAC: the common items worn in the bonus slots (the ammo slot is skipped)
        if key == "GetRawItemAC"
            && let Some(b) = self.entity.npcs.get(&id).and_then(|n| n.bot.as_deref())
        {
            return Some(f64::from(crate::bot::calc::raw_item_ac(&b.worn)));
        }
        // Lua_Bot::HasBotSpellEntry(spell_id)
        if key == "HasBotSpellEntry" {
            return Some(f64::from(u8::from(
                self.bot_has_bot_spell_entry(id, args[0] as u16),
            )));
        }
        if matches!(
            key,
            "FirstTaskInSet"
                | "LastTaskInSet"
                | "NextTaskInSet"
                | "EnabledTaskCount"
                | "ActiveTasksInSet"
                | "CompletedTasksInSet"
                | "TaskTimeLeft"
        ) {
            return Some(self.quest_task_set_get(id, key, args));
        }
        if key.starts_with("Mem") && key.contains("EXPModifier") {
            return Some(self.quest_exp_mod_get(id, key, args));
        }
        if matches!(
            key,
            "GetRunspeed"
                | "GetWalkspeed"
                | "IsBerserk"
                | "IsTargeted"
                | "GetClientMaxLevel"
                | "CalcCurrentWeight"
        ) {
            return self.quest_mob_more_get(id, key);
        }
        if crate::quest_mob_reads::KEYS.contains(&key) {
            return self.quest_mob_reads(id, key, args);
        }
        if matches!(
            key,
            "ActiveSpeakTask"
                | "ActiveSpeakActivity"
                | "DzHereId"
                | "CollectItemsCount"
                | "LearnDisciplinesCount"
        ) {
            return self.quest_mob_get_eq(id, key, args);
        }
        if matches!(key, "LearnListCount" | "LearnListAt") {
            return self.quest_learn_get(id, key, args);
        }
        // Client::GetWID (EntityList::GetClientByWID): the client's id in world
        if key == "GetWID" {
            return Some(f64::from(self.entity.clients.get(&id)?.wid));
        }
        if matches!(
            key,
            "GetEnvironmentDamageModifier" | "GetInvulnerableEnvironmentDamage"
        ) {
            let c = self.entity.clients.get(&id)?;
            return Some(if key == "GetEnvironmentDamageModifier" {
                f64::from(c.env_damage_mod.0)
            } else {
                f64::from(u8::from(c.env_damage_mod.1))
            });
        }
        if let Some(k) = key.strip_prefix("Inv:") {
            return self.quest_inv_get(id, k, args);
        }
        // Zone::IsSpecialBindLocation(x, y, z, heading): only x and y count
        if key == "IsSpecialBindLocation" {
            let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
            return Some(f64::from(u8::from(
                crate::bind_effects::special_bind_location(zone_id, args[0] as f32, args[1] as f32),
            )));
        }
        if key == "ZoneUptime" {
            // Timer::GetCurrentTime() / 1000
            return Some(f64::from(crate::timer::current_time() / 1000));
        }
        if key == "IsDiscTome" {
            return Some(f64::from(u8::from(
                self.is_disc_tome(args[0] as i64 as u32),
            )));
        }
        if key == "CanEnterZone" {
            // Client::CanEnterZone: args are the zone id (-1 this zone, 0 an unknown name) and the version
            // (a name no zone has stands for the unknown one: still true for a GM status)
            let name = match args[0] as i64 {
                -1 => "",
                zid => self.store.zone_name(zid as u32).unwrap_or("\0"),
            };
            let ok = self.can_enter_zone(id, name, args[1] as i32);
            return Some(f64::from(u8::from(ok)));
        }
        if key == "CalcEXP" {
            return self.quest_calc_exp(id, args[0] as i64 as u8, args[1] != 0.0);
        }
        if matches!(key, "GetItemCooldown" | "GetDisciplineTimer") {
            return self.quest_cooldown_get(id, key, args);
        }
        if id == 0 {
            return self.quest_group_get(key, args);
        }
        if matches!(
            key,
            "IsTaskEnabled" | "IsTaskAppropriate" | "TaskActivityDoneCount"
        ) {
            return self.quest_task_get(id, key, args);
        }
        if matches!(
            key,
            "GetActSpellDuration" | "GetActSpellCasttime" | "GetActSpellRange"
        ) {
            return self.quest_act_spell(id, key, args);
        }
        if matches!(key, "GetBandolierItemIcon" | "GetPotionBeltItemIcon") {
            return self.quest_client_num(id, key, args);
        }
        let npc = self.entity.npcs.get(&id);
        let t = npc.map(|n| &*n.npc_type);
        let c = self.entity.clients.get(&id);
        let ms = self.entity.mob_ref(id);
        // the formula view of the mob, for the combat stats
        // boxed: each call site of an unboxed Mob takes its own stack slot in a debug build
        let fm = || self.fighter(id);
        let f = self.rules.f();
        let r = &self.rules.formula;
        let class = ms
            .map(|m| m.class_)
            .map(|k| if k >= 20 { k - 19 } else { k });
        Some(match key {
            // the look of a material slot: an NPC's own, a client's from its worn items and its profile tints
            "GetEquipmentMaterial" | "GetEquipmentColor" | "GetArmorTint" => {
                let slot = usize::try_from(args[0] as i64).ok().filter(|&s| s < 9)?;
                if let Some(n) = npc {
                    return Some(match key {
                        "GetEquipmentMaterial" => f64::from(n.equipment_material(slot as u8)),
                        "GetArmorTint" => f64::from(n.armor_tint[slot]),
                        _ => f64::from(n.equipment_color(slot as u8)),
                    });
                }
                let c = c?;
                if key == "GetArmorTint" {
                    return Some(f64::from({ c.pp.item_tint.Slot[slot].Color }));
                }
                let mut s: crate::structs::emu::Spawn_Struct = crate::pod::zeroed();
                c.fill_equipment(&mut s);
                if key == "GetEquipmentMaterial" {
                    f64::from({ s.equipment.Slot[slot].Material })
                } else {
                    f64::from({ s.equipment_tint.Slot[slot].Color })
                }
            }
            "Buff:Max" => ms.map_or(0.0, |m| m.buffs.slots.len() as f64),
            // Mob::GetBuffSlotFromType
            "GetBuffSlotFromType" => {
                // the first buff with an effect of that type (-1: none)
                let kind = args[0] as i64 as i32;
                let found = ms?.buffs.slots.iter().position(|s| {
                    s.as_ref().is_some_and(|bf| {
                        self.spells
                            .get(bf.row.spell_id)
                            .is_some_and(|sp| sp.formula.effect_id.contains(&kind))
                    })
                });
                found.map_or(-1.0, |i| i as f64)
            }
            k if k.starts_with("Buff:") => {
                let slot = usize::try_from(args[0] as i64).ok()?;
                let bf = ms?.buffs.slots.get(slot)?.as_ref();
                // an empty slot is the unknown spell, everything else 0
                let Some(bf) = bf else {
                    return Some(if k == "Buff:GetSpellID" { 65535.0 } else { 0.0 });
                };
                let row = &bf.row;
                match k {
                    "Buff:GetCastOnX" => b(row.caston_x),
                    "Buff:GetCastOnY" => b(row.caston_y),
                    "Buff:GetCastOnZ" => b(row.caston_z),
                    "Buff:GetCasterID" => b(bf.caster),
                    "Buff:GetCasterLevel" => b(row.caster_level),
                    "Buff:GetCounters" => b(row.counters),
                    "Buff:GetDOTRune" => b(row.dot_rune),
                    "Buff:GetExtraDIChance" => b(row.ExtraDIChance),
                    "Buff:GetInstrumentModifier" => b(row.instrument_mod),
                    "Buff:GetMagicRune" => b(row.magic_rune),
                    "Buff:GetMeleeRune" => b(row.melee_rune),
                    "Buff:GetNumberOfHits" => b(row.numhits),
                    "Buff:GetSpellID" => b(row.spell_id),
                    "Buff:GetTicsRemaining" => b(row.ticsremaining),
                    "Buff:IsCasterClient" => b(self.entity.clients.contains_key(&bf.caster)),
                    "Buff:IsPersistentBuff" => b(row.persistent != 0),
                    // the root break chance, the virus spread time and the client update flag are not kept
                    _ => 0.0,
                }
            }
            // one copy of the mob view for all seven (a copy per arm overflows the debug stack)
            "GetMaxSTR" | "GetMaxSTA" | "GetMaxDEX" | "GetMaxAGI" | "GetMaxINT" | "GetMaxWIS"
            | "GetMaxCHA" => {
                c?;
                let m = fm()?;
                b(match key {
                    "GetMaxSTR" => f.max_str(&m, r),
                    "GetMaxSTA" => f.max_sta(&m, r),
                    "GetMaxDEX" => f.max_dex(&m, r),
                    "GetMaxAGI" => f.max_agi(&m, r),
                    "GetMaxINT" => f.max_int(&m, r),
                    "GetMaxWIS" => f.max_wis(&m, r),
                    _ => f.max_cha(&m, r),
                })
            }
            // m_pet_order: PetOrder::Follow 0, Sit 1, Guard 2, Feign 3
            "GetPetOrder" => b(
                match npc?
                    .pet
                    .as_ref()
                    .map(|p| p.order)
                    .or(npc?.loose_pet_order)
                    .unwrap_or(crate::pets::PetOrder::Follow)
                {
                    crate::pets::PetOrder::Follow => 0,
                    crate::pets::PetOrder::Sit => 1,
                    crate::pets::PetOrder::Guard => 2,
                    crate::pets::PetOrder::Feign => 3,
                },
            ),
            "IsTargetLockPet" => b(npc?.pet.as_ref()?.pet_type == 5),
            "IsAnimation" => b(npc?.pet.as_ref()?.pet_type == 1),
            // _IsTempPet: set by Mob::TemporaryPets, which also gives the pet its swarm owner
            "IsTemporaryPet" => b(npc?.swarm.is_some()),
            "GetPetSpellID" => b(npc?.pet.as_ref().map_or(npc?.pet_spell_id, |p| p.spell_id)),
            "IsAutoFireEnabled" => b(c?.combat.auto_fire),
            "GetDuelTarget" => b(c?.duel_target),
            "AutoSplitEnabled" => b({ c?.pp.autosplit } != 0),
            "IsMob" => b(ms.is_some()),
            "IsAura" => b(npc?.aura.is_some()),
            // beacons, doors, encounters, objects and traps are not mobs here
            "GetAC" => b(fm()?.ac),
            "GetATK" => b(fm()?.atk),
            // Client::CalcATK: the item, spell and AA ATK and the leadership offense bonus
            "CalcATK" => self.calc_atk(id)?,
            // Mob::GetModVulnerability(resist): 0..=9, 255 for every type, else 0
            "GetModVulnerability" => b(match args[0] as i64 {
                r @ 0..=9 => ms?.vulnerability_mod[r as usize],
                255 => ms?.vulnerability_mod[10],
                _ => 0,
            }),
            "GetDisplayAC" => {
                let m = fm()?;
                (1000 * (i64::from(f.ac_sum(&m, r, true)) + i64::from(f.compute_defense(&m, r)))
                    / 847) as f64
            }
            "GetHaste" => b(f.haste(&*fm()?, r, None)),
            // Mob::GetExtraHaste: an NPC's own value (its attack speed is not in it)
            "GetExtraHaste" => match npc {
                Some(n) => f64::from(n.extra_haste),
                None => b(fm()?.extra_haste),
            },
            "GetMana" => ms?.mana as f64,
            "GetManaRatio" => {
                let m = ms?;
                if m.max_mana == 0 {
                    100.0
                } else {
                    100.0 * m.mana as f64 / m.max_mana as f64
                }
            }
            // `Mob::base_size` of a client is never set (0; the oracle's `GetBaseSize`, DIFF_QUEST.md)
            "GetBaseSize" => npc.map_or_else(
                || {
                    let corpse = self.entity.corpses.get(&id);
                    corpse.map_or(0.0, |c| f64::from(c.loot.size))
                },
                |n| f64::from(n.npc_type.size),
            ),
            "GetAggroRange" => f64::from(npc?.aggro_range()),
            "GetAssistRange" => f64::from(npc?.assist_range()),
            "GetOrigBodyType" if self.entity.corpses.contains_key(&id) => 1.0,
            "GetOrigBodyType" => b(ms?.orig_bodytype),
            "GetInvisibleLevel" => b(ms?.invisible),
            "GetInvisibleUndeadLevel" => b(ms?.invisible_undead),
            "SeeInvisible" => b(ms?.see_invis),
            "SeeInvisibleUndead" => b(ms?.see_invis_undead),
            "SeeHide" => b(t?.see_hide != 0),
            "SeeImprovedHide" => b(t?.see_improved_hide != 0),
            // Mob::GetSpecialAbility
            "GetSpecialAbility" => {
                let a = usize::try_from(args[0] as i64).ok()?;
                b(*fm()?.special.get(a)?)
            }
            // Mob::GetSpecialAbilityParam
            "GetSpecialAbilityParam" => {
                let (a, p) = (
                    usize::try_from(args[0] as i64).ok()?,
                    usize::try_from(args[1] as i64).ok()?,
                );
                b(*fm()?.special_param.get(a)?.get(p)?)
            }
            // GetSpecialAbilityParam(SpecialAbility::Flurry, 0)
            "GetFlurryChance" => b(fm()?.special_param[5][0]),
            "GetHeroicStrikethrough" => b(fm()?.heroic_strikethrough),
            "GetResist" => b(f.get_resist(&*fm()?, args[0] as i64 as u8)),
            // Client::GetMR is the total of CalcResists, Mob::GetMR the base and the bonuses (mob.h:625)
            "GetMR" => b(fm()?.mr),
            "GetFR" => b(fm()?.fr),
            "GetCR" => b(fm()?.cr),
            "GetPR" => b(fm()?.pr),
            "GetDR" => b(fm()?.dr),
            "GetPhR" => b(fm()?.phr),
            "GetCorruption" => b(fm()?.corrup),
            // GetLevelCon(other) from the mob's own level, or GetLevelCon(my, other) (a missing argument reads 0)
            "GetLevelCon" => {
                let (my, other) = (args[0] as i64 as u8, args[1] as i64 as u8);
                b(if other == 0 {
                    f.level_con(r, ms?.level, my)
                } else {
                    f.level_con(r, my, other)
                })
            }
            "IsAIControlled" => b(fm()?.ai_controlled),
            "IsRoamer" => b(npc?.wp.roamer),
            "IsMoving" => b(ms?.moving),
            "IsTargetable" => b(match (npc, c) {
                (Some(n), _) => n.targetable,
                (None, Some(c)) => c.targetable,
                _ => true,
            }),
            "IsBoat" => b(npc?.is_boat),
            "IsDestructibleObject" => b(npc?.destructible),
            "IsFindable" => b(npc?.findable),
            // `Mob::trackable` starts true: only an npc_types row turns it off
            "IsTrackable" => b(t.map_or(c.map(|_| true), |t| Some(t.trackable))?),
            // PetType::Charmed / Familiar (Mob::Charmed is the same test; a client an NPC charmed has it too)
            "IsCharmed" | "Charmed" => b(c.is_some_and(|c| c.charmed_by.is_some())
                || npc
                    .and_then(|n| n.pet.as_ref())
                    .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)),
            "IsFamiliar" => b(npc?.pet.as_ref()?.pet_type == 0),
            "IsPetOwnerClient" => b(fm()?.pet_owner_client),
            "IsWarriorClass" => b(matches!(class?, 1 | 3 | 4 | 5 | 7 | 8 | 9 | 15 | 16)),
            "IsPureMeleeClass" => b(matches!(class?, 1 | 7 | 9 | 16)),
            "IsIntelligenceCasterClass" => b(matches!(class?, 5 | 8 | 11..=14)),
            "IsWisdomCasterClass" => b(matches!(class?, 2 | 3 | 4 | 6 | 10 | 15)),
            "HasShieldEquipped" => b(fm()?.shield),
            // (the formula snapshot of an NPC does not carry it)
            "HasTwoHanderEquipped" => b(match npc.filter(|n| n.bot.is_none()) {
                Some(n) => n.has_two_hander(),
                None => fm()?.two_hander,
            }),
            "HasTwoHandBluntEquipped" => b(fm()?.two_hand_blunt),
            "CanThisClassDoubleAttack" => b(f.can_this_class_double_attack(&*fm()?)),
            "CanThisClassParry" => b(f.can_this_class_parry(&*fm()?)),
            "CanThisClassDodge" => b(f.can_this_class_dodge(&*fm()?)),
            "CanThisClassRiposte" => b(f.can_this_class_riposte(&*fm()?)),
            "CanThisClassBlock" => b(f.can_this_class_block(&*fm()?)),
            "IsAttackAllowed" => b(self.is_attack_allowed(id, args[0] as i64 as u16)),
            // `HasOwner()` is the owner id: a pet, a bot, a merc, a charmed client; a swarm pet has none (`GetOwner()` finds its swarm owner)
            "HasOwner" => b(self.mob_has_owner(id)),
            "HasPet" => b(self.pet_of(id).is_some()),
            "GetPetType" => b(npc.map_or(255, |n| {
                n.pet
                    .as_ref()
                    .map(|p| p.pet_type)
                    .or(n.loose_pet_type)
                    .unwrap_or(255)
            })),
            "GetPet" => b(self.pet_of(id).unwrap_or(0)),
            "GetUltimateOwner" => b(self.cpp_ultimate_owner(id)),
            // Mob::GetMobTypeIdentifier: a client's character id, an NPC's type id
            "GetMobTypeIdentifier" => match (c, t) {
                (Some(c), _) => b(c.character_id),
                (_, Some(t)) => b(t.npc_id),
                _ => 0.0,
            },
            "GetMoney" => {
                let pp = &c?.pp;
                let (t, st) = (args[0] as i64, args[1] as i64);
                let v = match (t, st) {
                    (0, 0) => pp.copper,
                    (0, 1) => pp.copper_bank,
                    (0, 2) => pp.copper_cursor,
                    (1, 0) => pp.silver,
                    (1, 1) => pp.silver_bank,
                    (1, 2) => pp.silver_cursor,
                    (2, 0) => pp.gold,
                    (2, 1) => pp.gold_bank,
                    (2, 2) => pp.gold_cursor,
                    (3, 0) => pp.platinum,
                    (3, 1) => pp.platinum_bank,
                    (3, 2) => pp.platinum_cursor,
                    (3, 3) => pp.platinum_shared,
                    _ => 0,
                };
                f64::from(v as u32)
            }
            "GetCarriedPlatinum" => {
                let pp = &c?.pp;
                f64::from(
                    (pp.platinum as u32)
                        .wrapping_add(pp.gold as u32 / 10)
                        .wrapping_add(pp.silver as u32 / 100)
                        .wrapping_add(pp.copper as u32 / 1000),
                )
            }
            "GetEndurance" => ms?.endurance as f64,
            "GetEndurancePercent" => {
                let m = ms?;
                if m.max_end == 0 {
                    0.0
                } else {
                    f64::from((m.endurance as f32 / m.max_end as f32 * 100.0) as u8)
                }
            }
            "GetAAPercent" => b(fm()?.per_aa),
            "GetAAExp" => b(c?.pp.expAA),
            "GetBandolierItemID" => {
                let (s, i) = (args[0] as i64, args[1] as i64);
                if (0..=3).contains(&s) && (0..=3).contains(&i) {
                    b(c?.pp.bandoliers[s as usize].Items[i as usize].ID)
                } else {
                    0.0
                }
            }
            "GetPotionBeltItemID" => {
                let s = args[0] as i64;
                if (0..=4).contains(&s) {
                    b(c?.pp.potionbelt.Items[s as usize].ID)
                } else {
                    0.0
                }
            }
            // Client::GetSpellIDByBookSlot
            "GetSpellIDByBookSlot" => {
                let s = args[0] as i64;
                // the C++ lets slot 720 through (one past the book); that reads as nothing here
                b({ c?.pp.spell_book }
                    .get(usize::try_from(s).ok()?)
                    .copied()
                    .unwrap_or(0))
            }
            "GetSkillPoints" => b(c?.pp.points),
            "GetStartZone" => b(c?.pp.binds[4].zone_id),
            "GetIP" => b(c?.ip),
            "Connected" => b(c?.client_state == crate::client::ClientState::Connected),
            "InZone" => b(matches!(
                c?.client_state,
                crate::client::ClientState::Connected | crate::client::ClientState::LinkDead
            )),
            "IsMedding" => b(c?.is_medding()),
            "GetTargetRingX" => f64::from(c?.casting.target_ring[0]),
            "GetTargetRingY" => f64::from(c?.casting.target_ring[1]),
            "GetTargetRingZ" => f64::from(c?.casting.target_ring[2]),
            "GetAggroCount" => f64::from(c?.vitals.aggro_count),
            "TGB" => b(c?.tgb),
            // QuestManager::getlevel(type) of the initiator: 0 own, 1 group, 2 raid, 3 raid else group
            // else own, 4 level2; the averages are Group/Raid::GetAvgLevel (rounded half up)
            "QuestGetLevel" => {
                let own = f64::from(c?.level);
                let level2 = f64::from(c?.pp.level2);
                let name = self.name_of(id);
                let avg = |ls: Vec<f64>| {
                    (!ls.is_empty())
                        .then(|| (ls.iter().sum::<f64>() / ls.len() as f64 + 0.5).floor())
                };
                let group = || {
                    let g = self.groups.get_group_by_client_name(&name)?;
                    avg(g
                        .members
                        .iter()
                        .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                        .filter_map(|i| self.entity.mob_ref(i))
                        .map(|m| f64::from(m.level))
                        .collect())
                };
                let raid = || {
                    let r = self.raids.by_member(&name)?;
                    avg(r
                        .members
                        .iter()
                        .filter(|m| !m.name.is_empty())
                        .map(|m| f64::from(m.level))
                        .collect())
                };
                match args[0] as i64 {
                    0 => own,
                    1 => group().unwrap_or(0.0),
                    2 => raid().unwrap_or(0.0),
                    3 => raid().or_else(group).unwrap_or(own),
                    4 => level2,
                    _ => 0.0,
                }
            }
            // Client::CalcPriceMod(other, reverse): the merchant price factor against the NPC's faction
            "CalcPriceMod" => {
                f64::from(self.get_client_price_mod(id, args[0] as u16, args[1] != 0.0))
            }
            // Mob::GetAA(rank_id) / GetAAByAAID(aa_id): the rank value of the ability
            "GetAA" | "GetAAByAAID" => {
                let aa = &self.zone.as_ref()?.aa;
                let a = if key == "GetAA" {
                    aa.ability_by_rank(args[0] as i32)
                } else {
                    aa.ability(args[0] as i32)
                };
                let ranks = c
                    .map(|c| &c.aa.ranks)
                    .or(npc.and_then(|n| n.aa.as_ref()).map(|a| &a.ranks));
                b(a.and_then(|a| ranks?.get(&a.id)).map_or(0, |r| r.0))
            }
            // SkillCaps::GetSkillTrainLevel(class, skill, MaxLevel): 1 when the class has a cap row at
            // the max level, else 0 (the loop only ever reads that row)
            "GetSkillTrainLevel" => {
                let c = c?;
                let skill = args[0] as i64;
                let max_level = self.rules.i("Character:MaxLevel") as u8;
                b((1..=16).contains(&c.class_)
                    && (0..=78).contains(&skill)
                    && self
                        .combat_data
                        .caps
                        .contains_key(&(c.class_, max_level, skill as u8)))
            }
            // Client::GetRawItemAC: the AC of the common items worn, charm to power source
            "GetRawItemAC" => {
                use crate::item_data::ItemDataExt as _;
                let c = c?;
                let ac: i64 = (0..=21)
                    .filter_map(|s| c.items.inv.get(s))
                    .filter(|i| i.item.is_class_common())
                    .map(|i| i64::from(i.item.AC))
                    .sum();
                ac as f64
            }
            "GetEXPForLevel" => b(f.exp_for_level(&*fm()?, r, args[0] as i64 as u16)),
            // GetEXPPercentage: the position between this level's and the next one's experience
            "GetEXPPercentage" => {
                let m = fm()?;
                let lvl = u16::from(ms?.level);
                let (min, max) = (f.exp_for_level(&m, r, lvl), f.exp_for_level(&m, r, lvl + 1));
                let norm = if min != max {
                    (m.exp.wrapping_sub(min)) as f32 / (max.wrapping_sub(min)) as f32
                } else {
                    0.0
                };
                let scaled = (330.0 * norm) as i32;
                (f64::from(scaled) * 100.0 / 330.0).round()
            }
            "GetAnon" => f64::from(c?.pp.anon),
            "GetAFK" => f64::from(c?.is_afk),
            "GetBaseFace" | "GetFace" => f64::from(c?.pp.face),
            "GetBaseSTR" => f64::from(c?.pp.STR as u8),
            "GetBaseSTA" => f64::from(c?.pp.STA as u8),
            "GetBaseCHA" => f64::from(c?.pp.CHA as u8),
            "GetBaseDEX" => f64::from(c?.pp.DEX as u8),
            "GetBaseINT" => f64::from(c?.pp.INT as u8),
            "GetBaseAGI" => f64::from(c?.pp.AGI as u8),
            "GetBaseWIS" => f64::from(c?.pp.WIS as u8),
            "GetEXP" => f64::from(c?.pp.exp),
            "GetPVPPoints" => f64::from(c?.pp.PVPCurrentPoints),
            "GetRadiantCrystals" => f64::from(c?.pp.currentRadCrystals),
            "GetEbonCrystals" => f64::from(c?.pp.currentEbonCrystals),
            "GetRaidPoints" => f64::from(c?.pp.raid_leadership_points),
            "GetGroupPoints" => f64::from(c?.pp.group_leadership_points),
            "GetTotalSecondsPlayed" => f64::from(c?.total_seconds_played),
            "GetHorseId" => f64::from(c?.horse_id),
            "GetAAPoints" => f64::from(c?.pp.aapoints),
            "GetHunger" => f64::from(c?.pp.hunger_level),
            "GetThirst" => f64::from(c?.pp.thirst_level),
            "GetIntoxication" => f64::from(c?.pp.intoxication as i32),
            "GetNPCFactionID" => f64::from(t?.combat.faction),
            "IsMultiQuestEnabled" => f64::from(t?.multiquest_enabled),
            // NPC::HasAISpellEffect
            "HasAISpellEffect" => {
                f64::from(npc?.spell_effects.iter().any(|e| f64::from(e.0) == args[0]))
            }
            // Mob::HasSpecialAbilities
            "HasSpecialAbilities" => f64::from(npc?.ai.special.iter().any(|v| *v != 0)),
            "GetSpellFocusDMG" => f64::from(npc?.spell_focus.0),
            "GetSpellFocusHeal" => f64::from(npc?.spell_focus.1),
            "GetScore" => f64::from(npc_score(npc?)),
            "GetSpellScale" => f64::from(npc?.npc_type.combat.spell_scale),
            "GetHealScale" => f64::from(npc?.npc_type.combat.heal_scale),
            "GetAccuracyRating" => f64::from(t?.combat.accuracy),
            "GetAvoidanceRating" => f64::from(t?.combat.avoidance),
            "GetRawAC" => f64::from(t?.combat.ac),
            "GetAttackDelay" => f64::from(t?.combat.attack_delay),
            "GetAttackSpeed" => f64::from(t?.combat.attack_speed),
            "GetSlowMitigation" => f64::from(t?.combat.slow_mitigation),
            "GetFollowDistance" => f64::from(npc?.follow_distance as u32),
            "GetFollowCanRun" => f64::from(npc?.follow_can_run),
            "GetKeepsSoldItems" => f64::from(t?.keeps_sold_items),
            "GetNPCAggro" => f64::from(npc?.npc_aggro),
            "GetNPCSpellsID" => f64::from(t?.npc_spells_id),
            "GetNPCSpellsEffectsID" => f64::from(t?.npc_spells_effects_id),
            "GetNPCTintIndex" => f64::from(t?.m_npc_tint_id),
            "GetPrimSkill" => t?.combat.skill as f64,
            "GetSecSkill" => t?.combat.secondary_skill as f64,
            // BodyType::Animal
            "IsAnimal" => f64::from(npc?.bodytype == 21),
            "IsGuarding" => f64::from(npc?.guard_point[3] != 0.0),
            "IsRaidTarget" => f64::from(t?.raid_target),
            "IsRareSpawn" => f64::from(t?.rare_spawn),
            "IsUnderwaterOnly" => f64::from(t?.underwater),
            "GetMaxWp" => f64::from(npc?.wp.max_wp),
            // `wp_m` is only ever set by SetWaypointMax
            "GetWaypointMax" => 0.0,
            // NPC::GetMaxDamage(tlevel): the 40 to 49 band uses the NPC's own level (kept C++ quirk)
            "GetMaxDamage" => {
                let tl = args[0] as i64 as u8 as i64;
                (match tl {
                    ..40 => tl * 2 + 2,
                    40..50 => i64::from(npc?.level) * 25 / 10 + 2,
                    50..60 => (tl * 3 + 2) + (tl - 50) * 30,
                    _ => (tl * 3 + 2) + (tl - 50) * 35,
                }) as f64
            }
            "GetNPCHate" => npc?.combat.hate.hate_of(args[0] as u16) as f64,
            "GetSwarmOwner" => f64::from(npc?.swarm.as_ref().map_or(0, |s| s.owner)),
            // NPC::GetSwarmTarget
            "GetSwarmTarget" => f64::from(npc?.swarm.as_ref().map_or(0, |s| s.target)),
            "IsLDoNTrapped" => f64::from(npc?.ldon.trapped),
            "GetLDoNTrapType" => f64::from(npc?.ldon.trap_type),
            "GetLDoNTrapSpellID" => f64::from(npc?.ldon.spell_id),
            "IsLDoNLocked" => f64::from(npc?.ldon.locked),
            "GetLDoNLockedSkill" => f64::from(npc?.ldon.locked_skill),
            "IsLDoNTrapDetected" => f64::from(npc?.ldon.detected),
            // Mob::SetAA's answer: the rank is of an ability and the value is not above its max level for the
            // mob
            "SetAA:Check" => {
                let data = &self.zone.as_ref()?.aa;
                let env = crate::aa::Env {
                    data,
                    rules: crate::aa::AaRules::from_rules(&self.rules),
                    who: self.aa_subject(id)?,
                    required_exp: 0,
                };
                let a = data.ability_by_rank(args[0] as i32);
                b(a.is_some_and(|a| args[1] as i64 <= i64::from(env.max_level(a))))
            }
            _ => return None,
        })
    }

    /// `HostAction::ListOp`: the `EntityList` calls that change the zone
    pub(crate) async fn quest_list_op(&mut self, op: eq_quest_lua::ListOp) {
        use eq_quest_lua::ListOp;
        match op {
            // SetHateAmountOnEnt(who, hate, hate * 2): the second number is the damage (upstream quirk)
            ListOp::DoubleAggro(who) => {
                for n in self.entity.npcs.values_mut() {
                    if n.combat.hate.contains(who as u16) {
                        let h = n.combat.hate.hate_of(who as u16);
                        n.combat.hate.set_amounts(who as u16, h, h * 2);
                    }
                }
            }
            ListOp::HalveAggro(who) => {
                for n in self.entity.npcs.values_mut() {
                    if n.combat.hate.contains(who as u16) {
                        let h = n.combat.hate.hate_of(who as u16);
                        n.combat.hate.set_amounts(who as u16, h / 2, 0);
                    }
                }
            }
            ListOp::RemoveFromHateLists(who) | ListOp::RemoveFromTargets(who) => {
                self.remove_from_hate_lists(who as u16);
            }
            ListOp::ReplaceWithTarget { old, new } => {
                self.replace_with_target(old as u16, new as u16);
            }
            ListOp::DeleteNpcCorpses => {
                for c in self
                    .entity
                    .corpses
                    .values_mut()
                    .filter(|c| c.player.is_none())
                {
                    c.loot.depop = true;
                }
            }
            ListOp::DeletePlayerCorpses => {
                let ids: Vec<u16> = self
                    .entity
                    .corpses
                    .iter()
                    .filter(|(_, c)| c.player.is_some())
                    .map(|(&i, _)| i)
                    .collect();
                for id in ids {
                    self.delete_player_corpse(id).await;
                }
            }
            // EntityList::ChannelMessage(from, chan, language, message): Language::MaxValue skill
            ListOp::ChannelMessage {
                from,
                channel,
                language,
                message,
            } => {
                let msg = eq_db_repos::latin1_encode(&message);
                self.entity_channel_message(from as u16, channel, language, 100, &msg);
            }
            ListOp::ClearClientPetitionQueue => self.clear_client_petition_queue().await,
        }
    }

    /// (Mob::GetOwner)
    /// the entity that owns a pet or a swarm pet (`GetOwnerID` when that mob is in the zone)
    pub(crate) fn owner_of(&self, id: u16) -> Option<u16> {
        let n = self.entity.npcs.get(&id)?;
        let o = n
            .pet
            .as_ref()
            .map(|p| p.owner)
            .or_else(|| n.swarm.as_ref().map(|s| s.owner))
            .filter(|&o| o != 0)?;
        self.entity.mob_ref(o).map(|_| o)
    }

    /// `Group:` and `Raid:` reads (the mob id 0): the group or raid is `args[0]`
    fn quest_group_get(&self, key: &str, args: [f64; 2]) -> Option<f64> {
        let gid = args[0] as i64 as u32;
        let client = |name: &str| self.entity.by_name(name.as_bytes());
        Some(match key {
            "Group:GetLeader" => f64::from(client(&self.groups.get_group(gid)?.leader_name)?),
            // Group::GetMemberRole: MemberRoles (RoleAssist 1, RoleTank 2, RolePuller 4, kept here as the
            // role holders' names) and RoleLeader 8 for the leader; 0 for a mob not in the group
            "Group:GetMemberRole" => {
                let name = self.name_of(args[1] as i64 as u16);
                let g = self.groups.get_group(gid)?;
                if !g.members.iter().any(|m| m.name.eq_ignore_ascii_case(&name)) {
                    return Some(0.0);
                }
                let is = |n: &str| !n.is_empty() && n.eq_ignore_ascii_case(&name);
                let r = &g.roles;
                let role = u8::from(is(&r.main_assist))
                    | (u8::from(is(&r.main_tank)) << 1)
                    | (u8::from(is(&r.puller)) << 2)
                    | (u8::from(is(&g.leader_name)) << 3);
                f64::from(role)
            }
            "Raid:GetLeader" => f64::from(client(&self.raids.raids.get(&gid)?.leader)?),
            // Group / Raid::GetTotalGroupDamage(other): the damage on other's hate list of the members in
            // the zone (CheckAggro + GetHateAmount(member, true))
            "Group:GetTotalGroupDamage" | "Raid:GetTotalRaidDamage" => {
                let names: Vec<&str> = if key.starts_with("Group") {
                    let g = self.groups.get_group(gid)?;
                    g.members.iter().map(|m| m.name.as_str()).collect()
                } else {
                    let r = self.raids.raids.get(&gid)?;
                    r.members.iter().map(|m| m.name.as_str()).collect()
                };
                let ids: Vec<u16> = names
                    .into_iter()
                    .filter(|n| !n.is_empty())
                    .filter_map(client)
                    .collect();
                let other = self.entity.npcs.get(&(args[1] as i64 as u16));
                other.map_or(0.0, |n| {
                    n.combat
                        .hate
                        .entries()
                        .filter(|(id, _, _)| ids.contains(id))
                        .map(|(_, dmg, _)| dmg as u32 as f64)
                        .sum()
                })
            }
            // QuestManager::MerchantCountItem(npc_type_id, item): the charges of the item on the merchant's
            // temporary (sold back) list; 0 for no such merchant (class 41) or item
            "MerchantCountItem" => {
                let item = args[1] as i64 as u32;
                let merchant = self
                    .entity
                    .npcs
                    .values()
                    .any(|n| n.npc_type.npc_id == gid && n.class_ == 41);
                if !merchant || self.items.source.get_item(item).is_none() {
                    return Some(0.0);
                }
                self.merchants
                    .temporary
                    .get(&gid)
                    .and_then(|l| l.iter().find(|t| t.item == item))
                    .map_or(0.0, |t| f64::from(t.charges))
            }
            // Raid::GetLowestLevel: every member row with a name, 1000 for none
            "Raid:GetLowestLevel" => f64::from(
                self.raids
                    .raids
                    .get(&gid)?
                    .members
                    .iter()
                    .filter(|m| !m.name.is_empty())
                    .map(|m| u32::from(m.level))
                    .min()
                    .unwrap_or(1000),
            ),
            _ => return None,
        })
    }

    /// `QuestHost::mob_get_list`
    pub(crate) fn quest_mob_get_list(&self, id: u16, key: &str) -> Option<Vec<u32>> {
        let c = self.entity.clients.get(&id)?;
        let valid = |s: u32| s != 0 && self.spells.get(s as u16).is_some() && s < 0xFFFF;
        Some(match key {
            "GetZoneFlags" => {
                let mut v: Vec<u32> = c.zone_flags.iter().copied().collect();
                v.sort_unstable();
                v
            }
            "GetScribedSpells" => {
                let book = { c.pp.spell_book };
                book.into_iter().filter(|&s| valid(s)).collect()
            }
            "GetLearnedDisciplines" => {
                let d = { c.pp.disciplines.values };
                d.into_iter().filter(|&s| valid(s)).collect()
            }
            _ => return None,
        })
    }

    /// `QuestHost::mob_get_str`
    pub(crate) fn quest_mob_get_str(&self, id: u16, key: &str, args: [f64; 2]) -> Option<String> {
        if id == 0 {
            let gid = args[0] as i64 as u32;
            return match key {
                "Group:GetLeaderName" => Some(self.groups.get_group(gid)?.leader_name.clone()),
                // Group::IsLeader(name)'s membername list, one per line
                "Group:MemberNames" => Some(
                    self.groups
                        .get_group(gid)?
                        .members
                        .iter()
                        .map(|m| m.name.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                // Group::GetMemberRole(name): "name<TAB>role" per member
                "Group:MemberRoles" => {
                    let g = self.groups.get_group(gid)?;
                    let r = &g.roles;
                    Some(
                        g.members
                            .iter()
                            .map(|m| {
                                let is = |n: &str| !n.is_empty() && n.eq_ignore_ascii_case(&m.name);
                                let role = u8::from(is(&r.main_assist))
                                    | (u8::from(is(&r.main_tank)) << 1)
                                    | (u8::from(is(&r.puller)) << 2)
                                    | (u8::from(is(&g.leader_name)) << 3);
                                format!("{}\t{role}", m.name)
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    )
                }
                "Raid:GetLeaderName" => Some(self.raids.raids.get(&gid)?.leader.clone()),
                "TaskName" => Some(self.quest_task_name(args[0] as i64 as u32)),
                // eq.get_aa_name: Zone::GetAAName ("" without a zone)
                "AAName" => Some(self.aa_name(args[0] as i32)),
                // Expedition:GetLootEventBy*: args[1] is dz id * 2 + type
                "Dz:GetLootEvent" => {
                    let a = args[1] as i64;
                    Some(self.dz_loot_event((a / 2) as u32, gid, (a % 2) as u8))
                }
                // EQ::invslot::GetInvPossessionsSlotName
                "InvSlotName" => {
                    Some(crate::inventory::possessions_slot_name(args[0] as i64 as i16).to_string())
                }
                "Raid:GetGroupLeaderNames" => Some(
                    self.raids
                        .raids
                        .get(&gid)?
                        .members
                        .iter()
                        .filter(|m| m.is_group_leader)
                        .map(|m| m.name.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                _ => None,
            };
        }
        if matches!(
            key,
            "GetBandolierName" | "GetBandolierItemName" | "GetPotionBeltItemName"
        ) {
            return self.quest_client_str(id, key, args);
        }
        let m = self.entity.mob_ref(id)?;
        // Mob::GetConsiderColor(level): EQ::constants::GetConsiderColorName(GetLevelCon(level))
        if key == "GetConsiderColor" {
            use eq_formulas::exp::con;
            let other = args[0].clamp(0.0, 255.0) as u8;
            let c = self
                .rules
                .f()
                .level_con(&self.rules.formula, m.level, other);
            return Some(
                match c {
                    con::GREEN => "Green",
                    con::DARK_BLUE => "Dark Blue",
                    con::GRAY => "Gray",
                    con::WHITE | 20 => "White",
                    con::RED => "Red",
                    con::YELLOW => "Yellow",
                    con::LIGHT_BLUE => "Light Blue",
                    _ => "",
                }
                .into(),
            );
        }
        if key == "Buff:GetCasterName" {
            let slot = usize::try_from(args[0] as i64).ok()?;
            return Some(m.buffs.slots.get(slot)?.as_ref()?.row.caster_name.clone());
        }
        let class = if m.class_ >= 20 {
            m.class_ - 19
        } else {
            m.class_
        };
        let raw = m.class_;
        Some(match key {
            // Mob::GetArchetype (the class switch) and Mob::GetArchetypeName
            "GetArchetypeName" => match class {
                3..=5 | 8 | 15 => "Hybrid",
                2 | 6 | 10..=14 => "Caster",
                1 | 7 | 9 | 16 => "Melee",
                _ => "Hybrid",
            }
            .into(),
            // GetClassPlural: the GM classes and the rest are "Classes"
            "GetClassPlural" => match raw {
                1 => "Warriors",
                2 => "Clerics",
                3 => "Paladins",
                4 => "Rangers",
                5 => "Shadow Knights",
                6 => "Druids",
                7 => "Monks",
                8 => "Bards",
                9 => "Rogues",
                10 => "Shamans",
                11 => "Necromancers",
                12 => "Wizards",
                13 => "Magicians",
                14 => "Enchanters",
                15 => "Beastlords",
                16 => "Berserkers",
                _ => "Classes",
            }
            .into(),
            "AccountName" => String::from_utf8_lossy(&self.entity.clients.get(&id)?.account_name)
                .trim_end_matches('\0')
                .to_string(),
            // GetPlayerClassAbbreviation / GetPlayerRaceAbbreviation of the base class and race
            "GetClassAbbreviation" => [
                "WAR", "CLR", "PAL", "RNG", "SHD", "DRU", "MNK", "BRD", "ROG", "SHM", "NEC", "WIZ",
                "MAG", "ENC", "BST", "BER",
            ]
            // `Client::GetBaseClass` is the profile's class (`SetBaseClass` changes it, the mob's class stays)
            .get(
                self.entity
                    .clients
                    .get(&id)
                    .map_or(usize::from(class), |c| c.pp.class_ as usize)
                    .wrapping_sub(1),
            )
            .copied()
            .unwrap_or("UNK")
            .into(),
            "GetRaceAbbreviation" => match self.base_race_of(id) {
                1 => "HUM",
                2 => "BAR",
                3 => "ERU",
                4 => "ELF",
                5 => "HIE",
                6 => "DEF",
                7 => "HEF",
                8 => "DWF",
                9 => "TRL",
                10 => "OGR",
                11 => "HFL",
                12 => "GNM",
                128 => "IKS",
                130 => "VAH",
                330 => "FRG",
                522 => "DRK",
                _ => "UNK",
            }
            .into(),
            "GetRacePlural" => match self.base_race_of(id) {
                1 => "Humans",
                2 => "Barbarians",
                3 => "Erudites",
                4 => "Wood Elves",
                5 => "High Elves",
                6 => "Dark Elves",
                7 => "Half Elves",
                8 => "Dwarves",
                9 => "Trolls",
                10 => "Ogres",
                11 => "Halflings",
                12 => "Gnomes",
                128 => "Iksar",
                130 => "Vah Shir",
                330 => "Frogloks",
                522 => "Drakkin",
                _ => "Races",
            }
            .into(),
            _ => return None,
        })
    }

    /// `Mob::GetBaseRace`: a client's saved race, an NPC's type race
    pub(crate) fn base_race_of(&self, id: u16) -> u16 {
        self.entity
            .clients
            .get(&id)
            .map(|c| c.pp.race as u16)
            .or_else(|| self.entity.npcs.get(&id).map(|n| n.npc_type.race))
            .unwrap_or(0)
    }

    /// `MobOp::Set` for the keys that need the zone's async parts (the database, the item cache); the rest
    /// are `quest_mob_set`
    /// A quest setter (`MobOp::Set`) on entity `id`, as a script calls it; a fork may call it too
    pub async fn quest_mob_set_async(&mut self, id: u16, key: &'static str, a: [f64; 4]) {
        let n = a[0] as i64 as u32;
        match key {
            // Lua_Merc::Suspend
            "MercSuspend" => {
                if self.entity.npcs.get(&id).is_some_and(|n| n.merc.is_some()) {
                    self.merc_suspend(id).await;
                }
            }
            "AddEbonCrystals" | "AddRadiantCrystals" => {
                let ebon = key == "AddEbonCrystals";
                let rule = if ebon {
                    "Zone:EbonCrystalItemID"
                } else {
                    "Zone:RadiantCrystalItemID"
                };
                let item = self.rules.i(rule) as u32;
                self.add_crystal_kind(id, n, item, ebon, false).await;
            }
            "EnableTask" | "DisableTask" | "ResetTaskActivity" | "TaskSetSelector"
            | "UncompleteTask" => Box::pin(self.quest_task_set(id, key, a)).await,
            "SendWearChange" | "SetSlotTint" | "SetExtraHaste" | "SetPetOrder" | "SetPetType"
            | "AddLDoNLoss" | "AddLDoNWin" | "RemoveLDoNLoss" | "RemoveLDoNWin"
            | "SetLDoNPoints" | "SetAAEXPPercentage" | "RemoveAAPoints" | "ClearFeignAggro"
            | "OpenDoorsNear" | "SetAFK" | "SetFeigned" | "SetClientMaxLevel"
            | "SetConsumption" | "SetEXPEnabled" | "SetBindPoint" | "SetSkillPoints"
            | "IncreaseSkill" | "SetBaseClass" | "TrainDisc" | "UseDiscipline" => {
                self.quest_mob_more_set(id, key, a).await
            }
            // Client::SetPrimary/SecondaryWeaponOrnamentation(model): the held weapon takes the ornament's model,
            // is saved and resent, and the look goes to the zone. shortcut: the C++ also needs the slot's
            // inventory row to exist already; here the save writes it.
            "SetPrimaryWeaponOrnamentation" | "SetSecondaryWeaponOrnamentation" => {
                use crate::inventory_profile::invslot;
                let primary = key == "SetPrimaryWeaponOrnamentation";
                let slot = if primary {
                    invslot::slotPrimary
                } else {
                    invslot::slotSecondary
                };
                let Some(inst) = self.cl(id).and_then(|c| {
                    let i = c.items.inv.get_mut(slot)?;
                    i.ornament_idfile = n;
                    Some(i.clone())
                }) else {
                    return;
                };
                self.inv_save(id, crate::inventory::Save::Slot(slot)).await;
                self.send_item_packet(id, slot, &inst, crate::inventory::packet_type::TRADE);
                self.send_wear_change(id, if primary { 7 } else { 8 });
                if let Some(c) = self.cl(id) {
                    let which = if primary { "primary" } else { "secondary" };
                    c.message(
                        crate::worldserver::chat::YELLOW,
                        &format!("Your {which} weapon appearance has been modified."),
                    );
                }
            }
            "ResetLeadershipAA" => self.reset_leadership_aa(id).await,
            "RemoveTitle" => self.remove_title(id, a[0] as i32).await,
            "SendZoneFlagInfo" => self.send_zone_flag_info(id, a[0] as i64 as u16),
            "SendPEQZoneFlagInfo" => self.send_peq_zone_flag_info(id, a[0] as i64 as u16).await,
            // Client::LoadZoneFlags
            "LoadZoneFlags" => {
                let cid = self.entity.clients.get(&id).map(|c| c.character_id);
                if let Some(cid) = cid {
                    let flags = self.db.zone_flags(cid).await;
                    if let Some(c) = self.cl(id) {
                        c.zone_flags = flags.into_iter().collect();
                    }
                }
            }
            "SetItemCooldown"
            | "ResetItemCooldown"
            | "ResetDisciplineTimer"
            | "ResetAllDisciplineTimers"
            | "ResetCastbarCooldownBySlot"
            | "ResetAllCastbarCooldowns"
            | "ResetCastbarCooldownBySpellID" => self.quest_cooldown_set(id, key, a).await,
            // Client::LeaveGroup: a group of two (or its leader leaving) disbands, else the member is removed
            "LeaveGroup" => Box::pin(self.client_leave_group(id)).await,
            // Client::GoFish() / ForageItem() with the defaults (no guarantee, bait used)
            // boxed: their futures are big and this one is awaited from a small stack
            "GoFish" => Box::pin(self.go_fish(id, false, true)).await,
            "ForageItem" => Box::pin(self.forage_item(id, false)).await,
            // Client::Kick("Lua Quest") / WorldKick()
            "Kick" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.kick("Lua Quest");
                }
            }
            "WorldKick" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.world_kick();
                }
            }
            "RemoveEbonCrystals" | "RemoveRadiantCrystals" => {
                self.remove_crystals(id, n, key == "RemoveEbonCrystals", false)
                    .await;
            }
            "SetEbonCrystals" | "SetRadiantCrystals" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    if key == "SetEbonCrystals" {
                        c.pp.currentEbonCrystals = n;
                    } else {
                        c.pp.currentRadCrystals = n;
                    }
                    self.save_client_currency(id).await;
                    self.send_crystal_counts(id);
                }
            }
            // AddPlatinum(n): AddMoneyToPP(n * 1000 copper)
            "AddPlatinum" => {
                let coin = crate::loot::Coin {
                    platinum: n,
                    ..Default::default()
                };
                self.add_money_to_pp_update(id, coin, false).await;
            }
            // Client::SetLanguageSkill(language, skill) / IncreaseLanguageSkill(language[, increase])
            "SetLanguageSkill" | "IncreaseLanguageSkill" => {
                let lang = n as usize;
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return;
                };
                if lang >= c.pp.languages.len() {
                    return;
                }
                let v = if key == "SetLanguageSkill" {
                    a[1] as i64 as u8
                } else {
                    // the increase defaults to 1 as the C++ binding does
                    c.pp.languages[lang].saturating_add(if a[1] == 0.0 {
                        1
                    } else {
                        a[1] as i64 as u8
                    })
                }
                .min(100);
                c.pp.languages[lang] = v;
                let cid = c.character_id;
                let mut b = (100 + lang as u32).to_le_bytes().to_vec();
                b.extend(u32::from(v).to_le_bytes());
                c.queue(OP_SkillUpdate, b);
                // LANG_SKILL_IMPROVED
                c.message_string(270, 449);
                let sql = format!(
                    "REPLACE INTO `{}` (id, lang_id, value) VALUES ({cid}, {lang}, {v})",
                    self.db.t("character_languages")
                );
                self.queue_sql(cid, sql).await;
            }
            // Client::AddSkill(skill, value): up to the class cap (specialization rules included)
            "AddSkill" => {
                let skill = n as usize;
                let Some(c) = self.entity.clients.get(&id) else {
                    return;
                };
                if skill > crate::tradeskills::skill::HIGHEST_SKILL {
                    return;
                }
                let value = c.pp.skills[skill] + a[1] as i64 as u32;
                let (_, cap) = self.skill_caps_of(id, skill);
                let max = self.max_skill_after_specialization(id, skill, cap as u16);
                self.set_skill(id, skill, value.min(u32::from(max)) as u16)
                    .await;
            }
            "MaxSkills" => {
                if self.entity.clients.contains_key(&id) {
                    self.max_skills(id).await;
                }
            }
            "DyeArmorBySlot" => {
                self.quest_dye_armor_by_slot(id, n as u8, a[1] as i64 as u32, a[2] != 0.0)
                    .await;
            }
            "SetTint" => {
                if self.entity.clients.contains_key(&id) {
                    self.quest_set_tint(id, n as i16, a[1] as i64 as u32).await;
                }
            }
            "Undye" => {
                if self.entity.clients.contains_key(&id) {
                    self.quest_undye(id).await;
                }
            }
            // Client::MemSpell / UnmemSpell / ScribeSpell / UnscribeSpell and the by-id and all forms.
            // shortcut: update_client is always true (the client is told); UnscribeSpellBySpellID saves the
            // book at once where the C++ defers the save
            "MemSpell" | "ScribeSpell" => {
                if self.entity.clients.contains_key(&id) {
                    let (spell, slot) = (n as u16, a[1] as i64);
                    if slot >= 0 && key == "MemSpell" {
                        self.client_mem_spell(id, spell, slot as usize).await;
                    } else if slot >= 0 {
                        self.client_scribe_spell(id, spell, slot as usize).await;
                    }
                }
            }
            "UnmemSpell" | "UnmemSpellBySpellID" | "UnmemSpellAll" => {
                let Some(mem) = self.entity.clients.get(&id).map(|c| c.pp.mem_spells) else {
                    return;
                };
                let slots: Vec<usize> = match key {
                    "UnmemSpell" => (0..crate::zonedb::SPELL_GEM_COUNT)
                        .filter(|&g| g as i64 == a[0] as i64)
                        .collect(),
                    // Client::UnmemSpellBySpellID: the first gem with the spell
                    "UnmemSpellBySpellID" => (0..crate::zonedb::SPELL_GEM_COUNT)
                        .filter(|&g| mem[g] == n)
                        .take(1)
                        .collect(),
                    _ => (0..crate::zonedb::SPELL_GEM_COUNT)
                        .filter(|&g| self.spells.is_valid(mem[g]))
                        .collect(),
                };
                for g in slots {
                    self.client_unmem_spell(id, g).await;
                }
            }
            "UnscribeSpell" | "UnscribeSpellBySpellID" | "UnscribeSpellAll" => {
                let Some(book) = self.entity.clients.get(&id).map(|c| c.pp.spell_book) else {
                    return;
                };
                let slots: Vec<usize> = match key {
                    "UnscribeSpell" => (0..crate::zonedb::SPELLBOOK_SIZE)
                        .filter(|&g| g as i64 == a[0] as i64)
                        .collect(),
                    // Client::UnscribeSpellBySpellID: the first book slot with the spell
                    "UnscribeSpellBySpellID" => (0..crate::zonedb::SPELLBOOK_SIZE)
                        .filter(|&g| self.spells.is_valid(book[g]) && book[g] == n)
                        .take(1)
                        .collect(),
                    _ => (0..crate::zonedb::SPELLBOOK_SIZE)
                        .filter(|&g| book[g] != u32::MAX)
                        .collect(),
                };
                if !slots.is_empty() {
                    for g in slots {
                        self.client_unscribe_spell(id, g);
                    }
                    self.save_spells(id).await;
                }
            }
            // Client::TrainDiscBySpellID / UntrainDisc / UntrainDiscBySpellID / UntrainDiscAll / LearnDisciplines
            // (shortcut: LearnDisciplines does not hand its count back; update_client is always true)
            "TrainDiscBySpellID" => {
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return;
                };
                let mut d = c.pp.disciplines;
                let vals = d.values;
                if let Some(slot) = vals.iter().position(|&v| v == 0) {
                    d.values[slot] = n;
                    c.pp.disciplines = d;
                    let cid = c.character_id;
                    let sql = format!(
                        "REPLACE INTO `{}` (id, slot_id, disc_id) VALUES ({cid}, {slot}, {n})",
                        self.db.t("character_disciplines")
                    );
                    self.queue_sql(cid, sql).await;
                    self.send_discipline_update(id);
                    if let Some(c) = self.cl(id) {
                        c.message(
                            crate::inventory::chat_color::YELLOW,
                            "You have learned a new combat ability!",
                        );
                    }
                }
            }
            // Client::UntrainDisc / Client::UntrainDiscBySpellID
            "UntrainDisc" | "UntrainDiscBySpellID" => {
                let Some(vals) = self
                    .entity
                    .clients
                    .get(&id)
                    .map(|c| c.pp.disciplines.values)
                else {
                    return;
                };
                let slot = if key == "UntrainDisc" {
                    usize::try_from(a[0] as i64)
                        .ok()
                        .filter(|&s| s < vals.len())
                } else {
                    vals.iter().position(|&v| v == n)
                };
                if let Some(slot) = slot {
                    self.untrain_disc(id, slot).await;
                }
            }
            // Client::UntrainDiscAll
            "UntrainDiscAll" => {
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return;
                };
                let mut d = c.pp.disciplines;
                let vals = d.values;
                if vals.iter().any(|&v| v != 0) {
                    d.values = [0; 100];
                    c.pp.disciplines = d;
                    self.send_discipline_update(id);
                    self.save_disciplines(id).await;
                }
            }
            "LearnDisciplines" => {
                if self.entity.clients.contains_key(&id) {
                    self.client_learn_disciplines(id, n as u8, a[1] as i64 as u8)
                        .await;
                }
            }
            "ResetAA" => {
                if self.entity.clients.contains_key(&id) {
                    self.reset_aa(id).await;
                }
            }
            "RefundAA" => {
                if self.entity.clients.contains_key(&id) {
                    self.refund_aa(id).await;
                }
            }
            // Client::SetAAPoints: EVENT_AA_GAIN / EVENT_AA_LOSS, then the stats
            "SetAAPoints" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    let old = c.pp.aapoints;
                    c.pp.aapoints = n;
                    // Client::SetAAPoints: EVENT_AA_GAIN or EVENT_AA_LOSS with the change
                    if n != old {
                        let (event, change) = if n > old {
                            (crate::quest::Event::AaGain, n - old)
                        } else {
                            (crate::quest::Event::AaLoss, old - n)
                        };
                        c.pending_events.push((event, change.to_string()));
                    }
                    self.send_aa_stats(id);
                    self.flush_client_events(id);
                }
            }
            "SetStartZone" => {
                if self.entity.clients.contains_key(&id) {
                    self.set_start_zone(id, n, a[1] as f32, a[2] as f32, a[3] as f32, 0.0);
                }
            }
            // ClientTaskState::CompleteTask (task_manager.rs)
            "CompleteTask" => {
                if self.entity.clients.contains_key(&id) {
                    self.client_complete_task(id, n).await;
                }
            }
            // Client:LockSharedTask(lock) / Client:EndSharedTask([send_fail]): ClientTaskState::LockSharedTask /
            // ClientTaskState::EndSharedTask of the client's shared task
            "LockSharedTask" => self.lock_shared_task(id, a[0] != 0.0),
            "EndSharedTask" => {
                let t = self
                    .entity
                    .clients
                    .get(&id)
                    .map_or(0, |c| c.tasks.active_shared_task.task_id);
                if t != crate::tasks::TASKSLOTEMPTY {
                    self.end_shared_task(id, t, a[0] != 0.0);
                }
            }
            "FailTask" => {
                if self.entity.clients.contains_key(&id) {
                    self.fail_task(id, n).await;
                }
            }
            // Client::IncrementAlternateAdvancementRank(rank_id): the rank's ability granted one
            // point past what the character has, free
            "SendToGuildHall" => self.send_to_guild_hall(id).await,
            "GrantNameChange" => self.grant_name_change(id).await,
            "ClearNameChange" => self.clear_name_change(id).await,
            "IncrementAA" => {
                let ability = self
                    .zone
                    .as_ref()
                    .and_then(|z| z.aa.ability_by_rank(n as i32).map(|a| a.id));
                if let (Some(aa_id), Some(c)) = (ability, self.entity.clients.get(&id)) {
                    let points = c.aa.ranks.get(&aa_id).map_or(0, |r| r.0 as i32);
                    self.grant_aa(id, aa_id, points + 1, true).await;
                }
            }
            // Client::ScribeSpells(min_level, max_level) (the Lua method counts before it runs)
            "ScribeSpells" => {
                if self.entity.clients.contains_key(&id) {
                    let lv = |v: f64| v as i64 as u8;
                    self.client_scribe_spells(id, lv(a[0]), lv(a[1])).await;
                }
            }
            "SetHideMe" => {
                if self.entity.clients.contains_key(&id) {
                    self.set_hide_me(id, a[0] != 0.0).await;
                }
            }
            // Mob::RestoreHealth of a client: Client::SetMaxHP (nothing for a dead client; the hit points to
            // the max, then Save), then SendHPUpdate. An NPC goes the sync way (Mob::SetMaxHP)
            "RestoreHealth" if self.entity.clients.contains_key(&id) => {
                if self.entity.clients[&id].combat.dead {
                    return;
                }
                if let Some((_, max)) = self.mob_hp(id) {
                    self.set_hp_and_send(id, max);
                }
                Box::pin(self.client_save(id, 0)).await;
            }
            // Client::AddPVPPoints: the current and career points, Save, then SendPVPStats
            "AddPVPPoints" => {
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return;
                };
                c.pp.PVPCurrentPoints = c.pp.PVPCurrentPoints.wrapping_add(n);
                c.pp.PVPCareerPoints = c.pp.PVPCareerPoints.wrapping_add(n);
                Box::pin(self.client_save(id, 0)).await;
                self.send_pvp_stats(id);
            }
            // eq.collect_items(item, true): QuestManager::collectitems_processSlot deletes each match
            "CollectItemsRemove" => {
                for slot in self.collect_item_slots(id, n) {
                    self.delete_item_in_inventory(id, slot, 0, true, true).await;
                }
            }
            // eq.safe_move: Client::GoToSafeCoords(zone, instance), to this zone's safe point
            "GoToSafeCoords" => {
                let (zone_id, instance_id) = self
                    .zone
                    .as_ref()
                    .map_or((0, 0), |z| (z.zone_id, z.instance_id));
                self.move_pc_mode(
                    id,
                    zone_id,
                    instance_id,
                    [0.0; 4],
                    crate::client::ZoneMode::ZoneToSafeCoords,
                );
            }
            // eq.track_npc(entity_id): Client::SetTrackingID
            "SetTrackingID" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.tracking.id = n as u16;
                }
            }
            // Mob::RandomizeFeatures(send_illusion, set_variables). shortcut: the illusion always goes out and
            // the look is always kept (both flags true); a script asking otherwise needs the flags ported.
            "RandomizeFeatures" => {
                self.randomize_features(id);
            }
            // Mob::SetAA(rank_id, value, charges): the ability's rank value and charges
            "SetAA" => {
                let Some(data) = self.zone.as_ref().map(|z| z.aa.clone()) else {
                    return;
                };
                let Some(who) = self.aa_subject(id) else {
                    return;
                };
                let env = crate::aa::Env {
                    data: &data,
                    rules: crate::aa::AaRules::from_rules(&self.rules),
                    who,
                    required_exp: 0,
                };
                let state = match self.entity.clients.get_mut(&id) {
                    Some(c) => &mut c.aa,
                    None => match self.entity.npcs.get_mut(&id) {
                        Some(n) => &mut **n.aa.get_or_insert_with(Default::default),
                        None => return,
                    },
                };
                env.set_aa(state, a[0] as i32, a[1] as u32, a[2] as u32);
                // an NPC's CalcBonuses: the ranks become its AA bonuses and its max HP follows
                if let Some(n) = self.entity.npcs.get_mut(&id)
                    && let Some(aa) = n.aa.as_mut()
                {
                    aa.bonuses = env.calc_bonuses(aa);
                    crate::spell_effects::npc_calc_max_hp(n);
                }
            }
            _ => self.quest_mob_set(id, key, a),
        }
    }

    /// `MobOp::Set`
    pub(crate) fn quest_mob_set(&mut self, id: u16, key: &str, a: [f64; 4]) {
        // Sit, Stand and ScaleStats of a Merc
        if self.quest_merc_set(id, key, a) {
            return;
        }
        // the clients' keys
        match key {
            "BreakInvis" => self.client_break_invis(id),
            "Escape" => self.client_escape(id),
            "ClearXTargets" => self.client_clear_xtargets(id),
            "SetOOCRegen" => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.ooc_regen = Some(a[0] as i64);
                }
            }
            // Client::SetMaterial(inventory slot, item): for a known common item, the profile's material of the
            // slot takes what is worn there now (GetEquipmentMaterial; the item itself is not used)
            "SetMaterial" => {
                let item = a[1] as i64 as u32;
                if !self
                    .items
                    .source
                    .get_item(item)
                    .is_some_and(|d| d.ItemClass == 0)
                {
                    return;
                }
                let m = crate::inventory_profile::InventoryProfile::calc_material_from_slot(
                    a[0] as i64 as i16,
                );
                if m == 255 {
                    // materialInvalid
                    return;
                }
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return;
                };
                let mut s: crate::structs::emu::Spawn_Struct = crate::pod::zeroed();
                c.fill_equipment(&mut s);
                c.pp.item_material.Slot[usize::from(m)].Material =
                    s.equipment.Slot[usize::from(m)].Material;
            }
            // Client::SetStats / IncStats(type, value): a base stat (0 STR .. 6 CHA) set to 0..=255, or raised by
            // twice the value (capped at 255; as in the C++ unsigned sum, going under 0 also reads as 255),
            // then OP_IncreaseStats with the positive value in the stat's byte; 7..=11 send it empty
            "SetStats" | "IncStats" => {
                let (kind, v) = (a[0] as i64, a[1] as i64 as i16);
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return;
                };
                if !(0..=11).contains(&kind) {
                    return;
                }
                let mut p = vec![0u8; 141];
                if kind <= 6 {
                    if v > 0 {
                        p[1 + kind as usize] = v as u8;
                    }
                    let pp = &mut c.pp;
                    let cur =
                        [pp.STR, pp.STA, pp.AGI, pp.DEX, pp.INT, pp.WIS, pp.CHA][kind as usize];
                    let n = if key == "SetStats" {
                        i64::from(v).clamp(0, 255)
                    } else {
                        let n = i64::from(cur) + i64::from(v) * 2;
                        if (0..=255).contains(&n) { n } else { 255 }
                    } as u32;
                    match kind {
                        0 => pp.STR = n,
                        1 => pp.STA = n,
                        2 => pp.AGI = n,
                        3 => pp.DEX = n,
                        4 => pp.INT = n,
                        5 => pp.WIS = n,
                        _ => pp.CHA = n,
                    };
                }
                c.queue(eq_rof2::ops::OP_IncreaseStats, p);
            }
            // Client:CheckIncreaseSkill(skill, target[, chance_mod])
            "CheckIncreaseSkill" => {
                if (0.0..=f64::from(u16::MAX)).contains(&a[0]) {
                    let against = (a[1] != 0.0).then_some(a[1] as u16);
                    self.check_increase_skill(id, a[0] as usize, against, a[2] as i32);
                }
            }
            // NPC::DisplayWaypointInfo(client) / NPC::DescribeSpecialAbilities(client)
            "DisplayWaypointInfo" => self.display_waypoint_info(id, a[0] as i64 as u16),
            "DescribeSpecialAbilities" => self.describe_special_abilities(id, a[0] as i64 as u16),
            // Mob::CheckNumHitsRemaining(type, buff_slot, spell): the buff of a valid spell, else for Matching
            // Spells (7) the slot given, else every buff of the type, loses a hit
            "CheckNumHitsRemaining" => {
                let (kind, slot, spell) = (a[0] as i32, a[1] as i64, a[2] as i64 as u16);
                if self.spells.get(spell).is_some() {
                    self.check_numhits_of(id, spell, kind);
                } else if kind == 7 {
                    if let Ok(slot) = usize::try_from(slot) {
                        self.numhit_matching(id, slot);
                    }
                } else {
                    self.check_numhits_type(id, kind);
                }
            }
            // Mob::BuffFadeNonPersistDeath (a client's or an NPC's buffs)
            "BuffFadeNonPersistDeath" => self.fade_non_persist_buffs(id),
            // Mob::ModVulnerability(resist, value): 0..=9, 255 for every type; the value is an int16
            "ModVulnerability" => {
                let i = match a[0] as i64 {
                    r @ 0..=9 => r as usize,
                    255 => 10,
                    _ => return,
                };
                if let Some(m) = self.entity.mob_mut(id) {
                    m.vulnerability_mod[i] = a[1] as i64 as i16;
                }
            }
            // Client::OpenLFGuildWindow: OP_LFGuild of 8 bytes, the command 6 first
            "OpenLFGuildWindow" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.queue(eq_rof2::ops::OP_LFGuild, vec![6, 0, 0, 0, 0, 0, 0, 0]);
                }
            }
            // Client::CheckSpecializeIncrease(spell): a skill-up chance in the specialization of the spell's school
            "CheckSpecializeIncrease" => {
                let skill = self.spells.get(a[0] as i64 as u16).map(|s| s.formula.skill);
                if let Some(spec) = skill.and_then(crate::spells::casting_specialize_skill) {
                    self.check_increase_skill(id, spec, None, 0);
                }
            }
            // NPC::RecalculateSkills: nothing to do, `combat::npc_mob` sets the skills from the class, level and
            // the same double attack / dual wield overrides each time it builds the NPC
            "RecalculateSkills" => {}
            // Mob::RemovePet = SetPet(nullptr): the pet loses its owner and stays in the zone
            "RemovePet" => {
                if let Some(p) = self.pet_of(id)
                    && let Some(st) = self.entity.npcs.get_mut(&p).and_then(|n| n.pet.as_mut())
                {
                    st.owner = 0;
                }
            }
            // Mob::SetPet(pet): the old pet loses its owner, the new one (an NPC, not this mob) takes this one; 0
            // only frees the old. An NPC that was no pet keeps PetType::None (it stays when its owner goes)
            "SetPet" => {
                let new = a[0] as i64 as u16;
                if new == id {
                    return;
                }
                if let Some(p) = self.pet_of(id)
                    && let Some(st) = self.entity.npcs.get_mut(&p).and_then(|n| n.pet.as_mut())
                {
                    st.owner = 0;
                }
                let name = self.name_of(id).into_bytes();
                let owner_npc = !self.entity.clients.contains_key(&id);
                let owner_bot = self.entity.npcs.get(&id).is_some_and(|o| o.bot.is_some());
                if let Some(n) = self.entity.npcs.get_mut(&new) {
                    let st = n.pet.get_or_insert_with(|| {
                        crate::pets::PetState::new(
                            id,
                            name.clone(),
                            crate::pets::pet_type::NONE,
                            0,
                            0,
                        )
                    });
                    st.owner = id;
                    st.owner_name = name;
                    st.owner_npc = owner_npc;
                    st.owner_bot = owner_bot;
                }
            }
            "SetAllowBeneficial" => {
                if let Some(m) = self.entity.mob_mut(id) {
                    m.allow_beneficial = a[0] != 0.0;
                }
            }
            // Mob::ChangeHairColor .. ChangeDrakkinDetails: the look field only (inline in mob.h, no packet)
            "ChangeHairColor"
            | "ChangeBeardColor"
            | "ChangeEyeColor1"
            | "ChangeEyeColor2"
            | "ChangeHairStyle"
            | "ChangeLuclinFace"
            | "ChangeBeard"
            | "ChangeDrakkinHeritage"
            | "ChangeDrakkinTattoo"
            | "ChangeDrakkinDetails"
            | "ChangeHelmTexture" => {
                let v = a[0] as i64 as u8;
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    let t = std::sync::Arc::make_mut(&mut n.npc_type);
                    match key {
                        "ChangeHairColor" => t.haircolor = v,
                        "ChangeBeardColor" => t.beardcolor = v,
                        "ChangeEyeColor1" => t.eyecolor1 = v,
                        "ChangeEyeColor2" => t.eyecolor2 = v,
                        "ChangeHairStyle" => t.hairstyle = v,
                        "ChangeLuclinFace" => t.luclinface = v,
                        "ChangeBeard" => t.beard = v,
                        "ChangeDrakkinHeritage" => t.drakkin_heritage = u32::from(v),
                        "ChangeDrakkinTattoo" => t.drakkin_tattoo = u32::from(v),
                        "ChangeDrakkinDetails" => t.drakkin_details = u32::from(v),
                        _ => n.helmtexture = v,
                    }
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    // shortcut: a client's look is its profile (the Mob copy is not kept apart);
                    // ChangeHelmTexture has no client field
                    let p = &mut c.pp;
                    match key {
                        "ChangeHairColor" => p.haircolor = v,
                        "ChangeBeardColor" => p.beardcolor = v,
                        "ChangeEyeColor1" => p.eyecolor1 = v,
                        "ChangeEyeColor2" => p.eyecolor2 = v,
                        "ChangeHairStyle" => p.hairstyle = v,
                        "ChangeLuclinFace" => p.face = v,
                        "ChangeBeard" => p.beard = v,
                        "ChangeDrakkinHeritage" => p.drakkin_heritage = u32::from(v),
                        "ChangeDrakkinTattoo" => p.drakkin_tattoo = u32::from(v),
                        "ChangeDrakkinDetails" => p.drakkin_details = u32::from(v),
                        _ => {}
                    }
                }
                return;
            }
            // Mob::WearChange(slot, texture[, color[, hero_forge_model]]): OP_WearChange to everybody but the mob;
            // eq.wear_change(slot, texture[, hero_forge_model[, elite]]) also sets an NPC's weapon model
            // (NPC::NPCSlotTexture). shortcut: the color is not kept as the mob's armor tint
            "WearChange" | "wear_change" => {
                let Ok(slot) = u8::try_from(a[0] as i64) else {
                    return;
                };
                if slot > 8 {
                    return;
                }
                let texture = a[1] as i64 as u32;
                let (color, hero_forge, elite) = if key == "WearChange" {
                    (a[2] as i64 as u32, a[3] as i64 as u32, 0)
                } else {
                    (0, a[2] as i64 as u32, a[3] as i64 as u32)
                };
                if key == "wear_change"
                    && let Some(n) = self.entity.npcs.get_mut(&id)
                {
                    match slot {
                        7 => n.d_melee_texture1 = texture,
                        8 => n.d_melee_texture2 = texture,
                        _ => {}
                    }
                }
                // Mob::WearChange / SendTextureWC: SetMobTextureProfile
                let Some(m) = self.entity.mob_mut(id) else {
                    return;
                };
                m.set_texture_profile(slot, texture);
                let mut w: eq_rof2::structs::emu::WearChange_Struct = eq_rof2::pod::zeroed();
                w.spawn_id = id;
                w.material = texture;
                w.elite_material = elite;
                w.hero_forge_model = hero_forge;
                w.color.Color = color;
                w.wear_slot_id = slot;
                self.entity.queue_clients(
                    Some(id),
                    true,
                    eq_rof2::ops::OP_WearChange,
                    eq_rof2::pod::bytes(&w),
                );
                return;
            }
            // Mob::RestoreHealth (SetMaxHP + SendHPUpdate) / RestoreMana / RestoreEndurance
            "RestoreHealth" => {
                if let Some((_, max)) = self.mob_hp(id) {
                    self.set_hp_and_send(id, max);
                }
                return;
            }
            "RestoreMana" | "SetMana" | "RestoreEndurance" => {
                // Mob::SetMana runs CalcMaxMana first
                self.npc_refresh_max_mana(id);
                if let Some(m) = self.mob_mut(id) {
                    let (v, cap) = match key {
                        "SetMana" => (a[0] as i64, m.max_mana),
                        "RestoreMana" => (m.max_mana, m.max_mana),
                        _ => (m.max_end, m.max_end),
                    };
                    let v = v.clamp(0, cap.max(0));
                    if key == "RestoreEndurance" {
                        m.endurance = v;
                    } else {
                        m.mana = v;
                    }
                }
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.check_mana_end_update();
                }
                return;
            }
            // Mob::Gate(): the bind (a client) or the spawn point (an NPC)
            "Gate" => {
                self.gate(id, 0);
                return;
            }
            // NPC::GoToBind: GMMove to the spawn point (no message, no heal: that is Gate)
            "GotoBind" => {
                if let Some(spawn) = self.entity.npcs.get(&id).map(|n| n.spawn_point) {
                    self.gm_move_npc(id, spawn);
                }
                return;
            }
            "UnStun" => {
                self.unstun(id);
                return;
            }
            // Client::Stand / Sit / Duck: SetAppearance(eaStanding / eaSitting / eaCrouching)
            "Stand" | "Sit" | "Duck" => {
                if self.entity.clients.contains_key(&id) {
                    let ea = match key {
                        "Stand" => 0,
                        "Sit" => 1,
                        _ => 2,
                    };
                    // client.cpp:2572-2582: ignore_self = false
                    self.quest_set_appearance(id, ea, false);
                }
                return;
            }
            // Freeze / UnFreeze: the animation 102 / 100 to everyone
            "Freeze" | "UnFreeze" => {
                if self.entity.clients.contains_key(&id) {
                    self.send_appearance(id, 14, if key == "Freeze" { 102 } else { 100 }, true);
                }
                return;
            }
            "SetAnon" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.pp.anon = a[0] as i64 as u8;
                    // AppearanceType::Anonymous
                    self.send_appearance(id, 21, a[0] as i64 as u8 as u32, true);
                }
                return;
            }
            "SetEnvironmentDamageModifier" => {
                if let Some(c) = self.cl(id) {
                    c.env_damage_mod.0 = a[0] as i64 as i32;
                }
            }
            "SetInvulnerableEnvironmentDamage" => {
                if let Some(c) = self.cl(id) {
                    c.env_damage_mod.1 = a[0] != 0.0;
                }
            }
            "SetDueling" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.dueling = a[0] != 0.0;
                }
            }
            "SetDuelTarget" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.duel_target = a[0] as i64 as u16;
                }
            }
            "SetHorseId" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.horse_id = a[0] as i64 as u16;
                }
                return;
            }
            "SetHunger" | "SetThirst" => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    let v = a[0] as i64 as i32;
                    let shown = |v: i32| (if v > 6000 { 6000 } else { v }) as u32;
                    let (food, water) = if key == "SetHunger" {
                        c.pp.hunger_level = v;
                        (v as u32, shown(c.pp.thirst_level))
                    } else {
                        c.pp.thirst_level = v;
                        (shown(c.pp.hunger_level), v as u32)
                    };
                    let mut p = food.to_le_bytes().to_vec();
                    p.extend(water.to_le_bytes());
                    c.queue(eq_rof2::ops::OP_Stamina, p);
                }
                return;
            }
            _ => {}
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        match key {
            "MultiQuestEnable" => Arc::make_mut(&mut n.npc_type).multiquest_enabled = true,
            // NPC::AddSpellEffectToNPCList(id, base, limit, max, apply_bonus = true): a zero id does nothing, else CalcBonuses
            "AddAISpellEffect" => {
                if a[0] as i64 as u16 != 0 {
                    n.spell_effects.push((
                        a[0] as i64 as u16,
                        a[1] as i64 as i32,
                        a[2] as i64 as i32,
                        a[3] as i64 as i32,
                    ));
                    self.recalculate_buffs(id);
                }
            }
            // NPC::RemoveSpellEffectFromNPCList(id, apply_bonus = true)
            "RemoveAISpellEffect" => {
                n.spell_effects.retain(|e| f64::from(e.0) != a[0]);
                self.recalculate_buffs(id);
            }
            "SetSp2" => n.spawn_group_id = a[0] as i64 as u32,
            // NPC::pet_spell_id: every NPC has it; a pet's own state is kept in step
            "SetSpellFocusDMG" => n.spell_focus.0 = a[0] as i64 as i32,
            "SetSpellFocusHeal" => n.spell_focus.1 = a[0] as i64 as i32,
            "SetPetSpellID" => {
                n.pet_spell_id = a[0] as i64 as u16;
                if let Some(p) = n.pet.as_mut() {
                    p.spell_id = n.pet_spell_id;
                }
            }
            "SetFollowDistance" => n.follow_distance = a[0] as i64 as u32 as i32,
            "SetFollowCanRun" => n.follow_can_run = a[0] != 0.0,
            "SetKeepsSoldItems" => Arc::make_mut(&mut n.npc_type).keeps_sold_items = a[0] != 0.0,
            "SetPrimSkill" => {
                Arc::make_mut(&mut n.npc_type).combat.skill = a[0] as i64 as u8 as usize
            }
            "SetSecSkill" => {
                Arc::make_mut(&mut n.npc_type).combat.secondary_skill = a[0] as i64 as u8 as usize
            }
            "SetSaveWaypoint" => n.wp.save_wp = a[0] as i64 as u16 as i32,
            "SetCopper" => n.loot_coin.copper = a[0] as i64 as u32,
            "SetSilver" => n.loot_coin.silver = a[0] as i64 as u32,
            "SetGold" => n.loot_coin.gold = a[0] as i64 as u32,
            "SetPlatinum" => n.loot_coin.platinum = a[0] as i64 as u32,
            // AddCash is AddLootCash: the loot coin becomes these amounts
            "AddCash" => {
                n.loot_coin = crate::loot::Coin {
                    copper: a[0] as i64 as u32,
                    silver: a[1] as i64 as u32,
                    gold: a[2] as i64 as u32,
                    platinum: a[3] as i64 as u32,
                }
            }
            "SetLDoNTrapped" => n.ldon.trapped = a[0] != 0.0,
            "SetLDoNTrapType" => n.ldon.trap_type = a[0] as i64 as u8,
            "SetLDoNTrapSpellID" => n.ldon.spell_id = a[0] as i64 as u16,
            "SetLDoNLocked" => n.ldon.locked = a[0] != 0.0,
            "SetLDoNLockedSkill" => n.ldon.locked_skill = a[0] as i64 as u16,
            "SetLDoNTrapDetected" => n.ldon.detected = a[0] != 0.0,
            // NPC::SetNPCTintIndex
            // SetNPCTintIndex: only the appearance packet (the stored index is not changed)
            "SetNPCTintIndex" => {
                // AppearanceType::NPCTintIndex
                self.send_appearance(id, 39, a[0] as i64 as u32, true);
            }
            // Mob::SetDestructibleObject: the flag of the spawn packet (an NPC's here)
            "SetDestructibleObject" => n.destructible = a[0] != 0.0,
            _ => {}
        }
    }
}

/// `NPC::GetScore`: how hard the NPC is, 1 to 100 (the level, the hit points and damage over the level's base,
/// the special attacks and a spell list)
fn npc_score(n: &crate::npc::Npc) -> i32 {
    let lv = i32::from(n.level).min(70);
    let basedmg = (lv * 2) * (1 + lv / 100) - lv / 2;
    let hp = n.max_hp;
    let maxdmg = i64::from(n.npc_type.combat.max_damage);
    let (minx, basehp) = if lv < 46 {
        (
            ((f64::from(lv) - f64::from(lv) / 10.0) - 1.0).ceil() as i32,
            i64::from(lv * 10 + lv * lv),
        )
    } else {
        (
            (((f64::from(lv) - f64::from(lv) / 10.0) - 1.0) - ((f64::from(lv) - 45.0) / 2.0)).ceil()
                as i32,
            i64::from(lv * 10 + (lv * lv) * 4),
        )
    };
    let (mut hpcontrib, mut dmgcontrib, mut spccontrib) = (0, 0, 0);
    if hp > basehp {
        hpcontrib = (((hp as f32 / basehp as f32) * 1.5) as i32).min(5);
        if maxdmg > i64::from(basedmg) && basedmg != 0 {
            // integer division as the C++: (maxdmg / basedmg) * 1.5
            dmgcontrib = (((maxdmg / i64::from(basedmg)) as f64) * 1.5).ceil() as i32;
        }
        let has = |id: usize| n.ai.ability(id) != 0;
        // SpecialAbility ids: Enrage 2, Flurry 5, Rampage 3, AreaRampage 4, Summon 1, TripleAttack 6,
        // QuadrupleAttack 7, SlowImmunity 12, DualWield 8
        for (id, add) in [
            (2, 1),
            (5, 1),
            (3, 1),
            (4, 1),
            (1, 1),
            (6, 2),
            (7, 3),
            (12, 5),
            (8, 1),
        ] {
            if has(id) {
                spccontrib += add;
            }
        }
    }
    if n.npc_type.npc_spells_id > 12 {
        spccontrib += if lv < 16 {
            1
        } else {
            (f64::from(lv) / 15.0).floor() as i32
        };
    }
    (minx + hpcontrib + dmgcontrib + spccontrib).clamp(1, 100)
}

#[cfg(test)]
mod tests {
    /// Lua `Mob:SetDestructibleObject(true)`: the NPC is a destructible object (`IsDestructibleObject`).
    /// Before, the call was nil.
    #[test]
    fn a_script_makes_an_npc_destructible() {
        let (mut s, _, npc) = crate::spell_effects::tests::zone_fixture();
        assert_eq!(
            s.quest_mob_get(npc, "IsDestructibleObject", [0.0; 2]),
            Some(0.0)
        );
        s.quest_mob_set(npc, "SetDestructibleObject", [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            s.quest_mob_get(npc, "IsDestructibleObject", [0.0; 2]),
            Some(1.0)
        );
    }

    use super::*;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn server_with_npc(pos: [f32; 4]) -> (Server, u16) {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = NpcType {
            name: "Guard_Test".into(),
            ..Default::default()
        };
        let id = s.add_npc(Npc::new(Arc::new(t), 0, pos, None));
        (s, id)
    }

    #[test]
    fn set_npc_faction_id_changes_the_npcs_own_type_only() {
        let (mut s, id) = server_with_npc([0.0; 4]);
        let other = s.add_npc(Npc::new(
            s.entity.npcs[&id].npc_type.clone(),
            0,
            [0.0; 4],
            None,
        ));
        s.quest_set_npc_faction(id, 77);
        assert_eq!(s.entity.npcs[&id].npc_type.combat.faction, 77);
        assert_eq!(s.quest_mob_get(id, "GetNPCFactionID", [0.0; 2]), Some(77.0));
        assert_eq!(s.entity.npcs[&other].npc_type.combat.faction, 0);
        // not an NPC: no answer
        assert_eq!(s.quest_mob_get(60000, "GetNPCFactionID", [0.0; 2]), None);
    }

    #[test]
    fn multiquest_enable_sets_the_flag_the_hand_in_asks_for() {
        let (mut s, id) = server_with_npc([0.0; 4]);
        assert_eq!(
            s.quest_mob_get(id, "IsMultiQuestEnabled", [0.0; 2]),
            Some(0.0)
        );
        s.quest_mob_set(id, "MultiQuestEnable", [0.0; 4]);
        assert_eq!(
            s.quest_mob_get(id, "IsMultiQuestEnabled", [0.0; 2]),
            Some(1.0)
        );
    }

    #[test]
    fn try_move_along_teleports_along_the_heading_without_a_map() {
        // heading 128 + angle 0: sin(128 * 2 pi / 512) = 1, so +x
        let (mut s, id) = server_with_npc([10.0, 20.0, 5.0, 128.0]);
        s.quest_try_move_along(id, 5.0, 0.0);
        let n = &s.entity.npcs[&id];
        assert!(
            n.mv.commands.iter().any(|c| matches!(
                c,
                crate::movement::Cmd::Teleport { x, y, .. }
                    if (*x - 15.0).abs() < 1e-3 && (*y - 20.0).abs() < 1e-3
            )),
            "{:?}",
            n.mv.commands
        );
        // the angle adds to the heading: 128 + 128 = 256, cos = -1, so -y
        let (mut s, id) = server_with_npc([10.0, 20.0, 5.0, 128.0]);
        s.quest_try_move_along(id, 5.0, 128.0);
        assert!(s.entity.npcs[&id].mv.commands.iter().any(|c| matches!(
            c,
            crate::movement::Cmd::Teleport { x, y, .. }
                if (*x - 10.0).abs() < 1e-3 && (*y - 15.0).abs() < 1e-3
        )));
    }

    #[test]
    fn npc_getters_and_setters_work_on_the_npcs_own_state() {
        let (mut s, id) = server_with_npc([1.0, 2.0, 3.0, 64.0]);
        let get = |s: &Server, k: &str, a: f64| s.quest_mob_get(id, k, [a, 0.0]);
        // the type's values
        assert_eq!(get(&s, "GetNPCAggro", 0.0), Some(0.0));
        assert_eq!(get(&s, "IsGuarding", 0.0), Some(0.0));
        s.entity.npcs.get_mut(&id).unwrap().guard_point = [1.0, 2.0, 3.0, 9.0];
        assert_eq!(get(&s, "IsGuarding", 0.0), Some(1.0));
        // GetMaxDamage: below 40, the 40s use this NPC's level (0 here), the 50s and over
        assert_eq!(get(&s, "GetMaxDamage", 10.0), Some(22.0));
        assert_eq!(get(&s, "GetMaxDamage", 45.0), Some(2.0));
        assert_eq!(get(&s, "GetMaxDamage", 55.0), Some(167.0 + 150.0));
        assert_eq!(get(&s, "GetMaxDamage", 60.0), Some(182.0 + 350.0));
        // setters
        s.quest_mob_set(id, "SetFollowDistance", [400.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetFollowCanRun", [1.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetPrimSkill", [7.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetLDoNLockedSkill", [300.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetLDoNTrapped", [1.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "AddCash", [1.0, 2.0, 3.0, 4.0]);
        s.quest_mob_set(id, "SetGold", [9.0, 0.0, 0.0, 0.0]);
        assert_eq!(get(&s, "GetFollowDistance", 0.0), Some(400.0));
        assert_eq!(get(&s, "GetFollowCanRun", 0.0), Some(1.0));
        assert_eq!(get(&s, "GetPrimSkill", 0.0), Some(7.0));
        assert_eq!(get(&s, "GetLDoNLockedSkill", 0.0), Some(300.0));
        assert_eq!(get(&s, "IsLDoNTrapped", 0.0), Some(1.0));
        let c = &s.entity.npcs[&id].loot_coin;
        assert_eq!((c.copper, c.silver, c.gold, c.platinum), (1, 2, 9, 4));
        // hate: an entry
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .combat
            .hate
            .add(77, 40, 0);
        assert_eq!(get(&s, "GetNPCHate", 77.0), Some(40.0));
        assert_eq!(get(&s, "GetNPCHate", 78.0), Some(0.0));
    }

    /// Client:BreakInvis drops plain invisibility and hiding and tells the others; Mob:RemovePet frees
    /// the pet; Client:CalcPriceMod is the merchant's factor.
    #[test]
    fn break_invis_remove_pet_price_mod_consider_color_and_escape() {
        let (mut s, npc) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.pp.CHA = 75;
        let me = s.entity.add_client(c);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        let other = s.entity.add_client(c);
        let shown = |s: &Server| {
            s.entity.clients[&other]
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_SpawnAppearance)
                .count()
        };
        s.quest_mob_set(me, "BreakInvis", [0.0; 4]);
        assert_eq!(shown(&s), 0, "not invisible: nothing");
        s.entity.clients.get_mut(&me).unwrap().lead_bonus.offense = 7;
        assert_eq!(s.calc_atk(me), Some(7.0));
        s.entity.mob_mut(me).unwrap().invisible = 1;
        s.entity.clients.get_mut(&me).unwrap().combat.hidden = true;
        s.quest_mob_set(me, "BreakInvis", [0.0; 4]);
        assert_eq!(shown(&s), 1);
        assert_eq!(s.entity.mob_ref(me).unwrap().invisible, 0);
        assert!(!s.entity.clients[&me].combat.hidden);

        s.entity.npcs.get_mut(&npc).unwrap().pet =
            Some(crate::pets::PetState::new(me, b"Owner".to_vec(), 0, 0, 0));
        assert_eq!(s.pet_of(me), Some(npc));
        s.quest_mob_set(me, "RemovePet", [0.0; 4]);
        assert_eq!(s.pet_of(me), None);
        assert!(s.entity.npcs.contains_key(&npc), "the pet stays");
        // Mob:SetPet: the NPC is the pet again, then another mob's; 0 frees it
        s.quest_mob_set(me, "SetPet", [f64::from(npc), 0.0, 0.0, 0.0]);
        assert_eq!(s.pet_of(me), Some(npc));
        s.quest_mob_set(other, "SetPet", [f64::from(npc), 0.0, 0.0, 0.0]);
        assert_eq!((s.pet_of(me), s.pet_of(other)), (None, Some(npc)));
        s.quest_mob_set(other, "SetPet", [0.0; 4]);
        assert_eq!(s.pet_of(other), None);

        s.entity.mob_mut(me).unwrap().level = 10;
        let color = |s: &Server, l: f64| s.quest_mob_get_str(me, "GetConsiderColor", [l, 0.0]);
        assert_eq!(color(&s, 10.0).as_deref(), Some("White"));
        assert_eq!(color(&s, 12.0).as_deref(), Some("Yellow"));
        assert_eq!(color(&s, 20.0).as_deref(), Some("Red"));
        assert_eq!(color(&s, 1.0).as_deref(), Some("Gray"));

        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(me, 10, 10);
        s.quest_mob_set(me, "Escape", [0.0; 4]);

        // eq.merchant_count_item: only a merchant's sold-back row of a known item counts
        let count = |s: &Server| s.quest_mob_get(0, "MerchantCountItem", [77.0, 1001.0]);
        s.merchants.temporary.insert(
            77,
            vec![crate::merchant::TempMerchantEntry {
                npcid: 77,
                slot: 1,
                item: 1001,
                charges: 4,
                origslot: 1,
            }],
        );
        Arc::make_mut(&mut s.entity.npcs.get_mut(&npc).unwrap().npc_type).npc_id = 77;
        assert_eq!(count(&s), Some(0.0), "not a merchant");
        s.entity.npcs.get_mut(&npc).unwrap().class_ = 41;
        assert_eq!(count(&s), Some(0.0), "no such item");
        let mut src = crate::item_data::DbItems::default();
        let mut it: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        it.ID = 1001;
        src.insert(it);
        s.items.source = Box::new(src);
        assert_eq!(count(&s), Some(4.0));

        // Client:SetStats / IncStats: CHA 75 -> 80 -> 90; down past 0 reads 255 (the C++ unsigned sum); the
        // packet carries the positive value in the stat's byte
        s.quest_mob_set(me, "SetStats", [6.0, 80.0, 0.0, 0.0]);
        s.quest_mob_set(me, "IncStats", [6.0, 5.0, 0.0, 0.0]);
        assert_eq!({ s.entity.clients[&me].pp.CHA }, 90);
        s.quest_mob_set(me, "IncStats", [0.0, -100.0, 0.0, 0.0]);
        assert_eq!({ s.entity.clients[&me].pp.STR }, 255);
        s.quest_mob_set(me, "SetStats", [1.0, 300.0, 0.0, 0.0]);
        assert_eq!({ s.entity.clients[&me].pp.STA }, 255);
        let inc: Vec<Vec<u8>> = s.entity.clients[&me]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_IncreaseStats)
            .map(|(_, d)| d.clone())
            .collect();
        assert_eq!(inc.len(), 4);
        assert_eq!(
            (inc[0].len(), inc[0][7], inc[1][7], inc[2][1]),
            (141, 80, 5, 0)
        );
        s.quest_mob_set(me, "SetStats", [12.0, 1.0, 0.0, 0.0]);
        assert_eq!(
            s.entity.clients[&me]
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_IncreaseStats)
                .count(),
            4,
            "mana (12) is not a stat here"
        );
        s.entity.clients.get_mut(&me).unwrap().pp.CHA = 75;

        // Client:OpenLFGuildWindow, Client:FilteredMessage (filter 0 is always shown, one past the list never)
        s.quest_mob_set(me, "OpenLFGuildWindow", [0.0; 4]);
        assert_eq!(
            s.entity.clients[&me]
                .outbox
                .last()
                .map(|(o, d)| (*o, d.clone())),
            Some((eq_rof2::ops::OP_LFGuild, vec![6, 0, 0, 0, 0, 0, 0, 0]))
        );
        let n = s.entity.clients[&me].outbox.len();
        for filter in [0, 9999] {
            s.quest_mob_op(
                me,
                eq_quest_lua::MobOp::FilteredMessage {
                    sender: 0,
                    typ: 15,
                    filter,
                    text: "hi".into(),
                },
            );
        }
        assert_eq!(s.entity.clients[&me].outbox.len(), n + 1);
        // Client:SendWebLink: the site and two NULs
        s.quest_mob_op(me, eq_quest_lua::MobOp::WebLink("eq.example".into()));
        let link = s.entity.clients[&me]
            .outbox
            .iter()
            .rev()
            .find(|(o, _)| *o == eq_rof2::ops::OP_Weblink)
            .map(|(_, d)| d.clone());
        assert_eq!(link.as_deref(), Some(&b"eq.example\0\0"[..]));
        assert!(
            !s.entity.npcs[&npc].combat.hate.contains(me),
            "off the hate list"
        );
        assert_ne!(s.entity.mob_ref(me).unwrap().invisible, 0, "and invisible");

        let buy = s
            .quest_mob_get(me, "CalcPriceMod", [f64::from(npc), 0.0])
            .unwrap();
        let sell = s
            .quest_mob_get(me, "CalcPriceMod", [f64::from(npc), 1.0])
            .unwrap();
        assert_eq!(
            (buy, sell),
            (1.0, 1.0),
            "indifferent, CHA 75: no change either way"
        );
    }

    /// Mob:SendAppearanceEffect: the nonzero effects are kept, the packet goes to all or to one client
    #[test]
    fn send_appearance_effect_keeps_the_effects_and_picks_the_receiver() {
        use eq_quest_lua::MobOp;
        let (mut s, npc) = server_with_npc([0.0; 4]);
        let mut ids = vec![];
        for _ in 0..2 {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            ids.push(s.entity.add_client(c));
        }
        let got = |s: &Server, c: u16| -> Vec<Vec<u8>> {
            s.entity.clients[&c]
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_LevelAppearance)
                .map(|(_, d)| d.clone())
                .collect()
        };
        let op = |to| MobOp::AppearanceEffect {
            parms: [11, 0, 33, 0, 0],
            to,
        };
        s.quest_mob_op(npc, op(None));
        let (a, b) = (got(&s, ids[0]), got(&s, ids[1]));
        assert_eq!((a.len(), b.len()), (1, 1), "everyone");
        assert_eq!(a[0].len(), 64);
        assert_eq!(&a[0][4..8], &11u32.to_le_bytes());
        assert_eq!(
            &a[0][28..32],
            &33u32.to_le_bytes(),
            "parm3 after two (parm, a, b)"
        );
        let kept: Vec<_> = s.entity.npcs[&npc]
            .appearance_effects
            .iter()
            .filter(|e| e.0 != 0)
            .copied()
            .collect();
        assert_eq!(kept, vec![(11, 0), (33, 0)]);
        s.quest_mob_op(npc, op(Some(u32::from(ids[1]))));
        assert_eq!(
            (got(&s, ids[0]).len(), got(&s, ids[1]).len()),
            (1, 2),
            "one client"
        );
    }

    /// eq.wear_change sets an NPC's weapon model and shows it; Mob:WearChange only shows it
    #[test]
    fn wear_change_shows_the_new_look_and_sets_an_npcs_weapon_model() {
        let (mut s, npc) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        let watcher = s.entity.add_client(c);
        let sent = |s: &mut Server| {
            s.cl(watcher)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_WearChange)
                .count()
        };
        s.quest_mob_set(npc, "wear_change", [7.0, 20.0, 0.0, 0.0]);
        assert_eq!(s.entity.npcs[&npc].d_melee_texture1, 20);
        assert_eq!(s.entity.npcs[&npc].equipment_material(7), 20);
        assert_eq!(
            s.quest_mob_get(npc, "GetEquipmentMaterial", [7.0, 0.0]),
            Some(20.0)
        );
        assert_eq!(
            s.quest_mob_get(npc, "GetEquipmentMaterial", [9.0, 0.0]),
            None
        );
        assert_eq!(
            s.quest_mob_get(watcher, "GetEquipmentMaterial", [7.0, 0.0]),
            Some(0.0),
            "a client with nothing in hand"
        );
        assert_eq!(sent(&mut s), 1);
        s.quest_mob_set(npc, "WearChange", [8.0, 21.0, 0.0, 0.0]);
        assert_eq!(s.entity.npcs[&npc].d_melee_texture2, 0, "the look only");
        assert_eq!(sent(&mut s), 2);
        // a slot past the weapons does nothing
        s.quest_mob_set(npc, "wear_change", [9.0, 1.0, 0.0, 0.0]);
        assert_eq!(sent(&mut s), 2);
    }

    #[test]
    fn client_getters_read_the_profile() {
        let (mut s, _) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.pp.STR = 91;
        c.pp.face = 3;
        c.pp.hunger_level = 4000;
        c.pp.exp = 12345;
        c.pp.aapoints = 7;
        c.is_afk = true;
        c.horse_id = 42;
        c.total_seconds_played = 99;
        let id = s.entity.add_client(c);
        let get = |k: &str| s.quest_mob_get(id, k, [0.0; 2]);
        assert_eq!(get("GetBaseSTR"), Some(91.0));
        assert_eq!(get("GetFace"), Some(3.0));
        assert_eq!(get("GetHunger"), Some(4000.0));
        assert_eq!(get("GetEXP"), Some(12345.0));
        assert_eq!(get("GetAAPoints"), Some(7.0));
        assert_eq!(get("GetAFK"), Some(1.0));
        assert_eq!(get("GetHorseId"), Some(42.0));
        assert_eq!(get("GetTotalSecondsPlayed"), Some(99.0));
        assert_eq!(get("InZone"), Some(0.0), "not connected yet");
        assert_eq!(get("GetAggroCount"), Some(0.0));
        assert_eq!(get("GetTargetRingX"), Some(0.0));
        {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.client_state = crate::client::ClientState::LinkDead;
            c.vitals.aggro_count = 2;
            c.casting.target_ring = [1.5, -2.0, 3.0];
        }
        let get = |s: &mut Server, k: &str| s.quest_mob_get(id, k, [0.0; 2]);
        assert_eq!(
            get(&mut s, "InZone"),
            Some(1.0),
            "a linkdead client is in the zone"
        );
        assert_eq!(get(&mut s, "GetAggroCount"), Some(2.0));
        assert_eq!(get(&mut s, "GetTargetRingY"), Some(-2.0));
        assert_eq!(get(&mut s, "GetTargetRingZ"), Some(3.0));
        assert!(get(&mut s, "IsMedding").is_some());
        assert_eq!(get(&mut s, "TGB"), Some(0.0));
        s.entity.clients.get_mut(&id).unwrap().tgb = true;
        assert_eq!(get(&mut s, "TGB"), Some(1.0));
        assert_eq!(get(&mut s, "GetRawItemAC"), Some(0.0), "nothing worn");
        let max = s.rules.i("Character:MaxLevel") as u8;
        let class = s.entity.clients[&id].class_;
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((class, max, 5), 10);
        let train =
            |s: &mut Server, skill: f64| s.quest_mob_get(id, "GetSkillTrainLevel", [skill, 0.0]);
        assert_eq!(
            train(&mut s, 5.0),
            Some(f64::from(u8::from((1..=16).contains(&class))))
        );
        assert_eq!(train(&mut s, 6.0), Some(0.0));
        // an NPC has none of it
        assert_eq!(s.quest_mob_get(1, "GetHunger", [0.0; 2]), None);
    }

    #[test]
    fn task_reads_use_the_clients_task_state() {
        let (mut s, npc) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.tasks.enable_task(5);
        let id = s.entity.add_client(c);
        let get = |s: &Server, k: &str, a: f64, b: f64| s.quest_mob_get(id, k, [a, b]);
        assert_eq!(get(&s, "IsTaskEnabled", 5.0, 0.0), Some(1.0));
        assert_eq!(get(&s, "IsTaskEnabled", 6.0, 0.0), Some(0.0));
        // a task that is not loaded is not appropriate; an activity of a task not held counts 0
        assert_eq!(get(&s, "IsTaskAppropriate", 99.0, 0.0), Some(0.0));
        assert_eq!(get(&s, "TaskActivityDoneCount", 5.0, 1.0), Some(0.0));
        // only a client has them
        assert_eq!(s.quest_mob_get(npc, "IsTaskEnabled", [5.0, 0.0]), None);
        assert_eq!(
            s.quest_mob_get_str(0, "TaskName", [99.0, 0.0]).as_deref(),
            Some("")
        );
    }

    #[test]
    fn pet_duel_and_name_reads_of_batch_three() {
        let (mut s, npc) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.account_name = b"acct1\0".to_vec();
        c.pp.race = 128;
        c.pp.class_ = 5;
        c.mob.class_ = 5;
        let id = s.entity.add_client(c);
        let get = |s: &Server, i: u16, k: &str| s.quest_mob_get(i, k, [0.0; 2]);
        let gs = |s: &Server, i: u16, k: &str| s.quest_mob_get_str(i, k, [0.0; 2]);
        // a client's max stat is the formula's, an NPC has none here
        assert!(get(&s, id, "GetMaxSTR").is_some_and(|v| v >= 255.0));
        assert_eq!(get(&s, npc, "GetMaxSTR"), None);
        assert_eq!(gs(&s, id, "AccountName").as_deref(), Some("acct1"));
        assert_eq!(gs(&s, id, "GetRaceAbbreviation").as_deref(), Some("IKS"));
        assert_eq!(gs(&s, id, "GetClassAbbreviation").as_deref(), Some("SHD"));
        // `Client::GetBaseClass` is the profile's class: SetBaseClass moves the abbreviation, not the mob's class
        s.entity.clients.get_mut(&id).unwrap().pp.class_ = 4;
        assert_eq!(gs(&s, id, "GetClassAbbreviation").as_deref(), Some("RNG"));
        s.entity.clients.get_mut(&id).unwrap().pp.class_ = 5;
        assert_eq!(get(&s, id, "IsAutoFireEnabled"), Some(0.0));
        s.quest_mob_set(id, "SetDuelTarget", [9.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetDueling", [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(get(&s, id, "GetDuelTarget"), Some(9.0));
        assert!(s.entity.clients[&id].dueling);
        // a pet NPC: order, type, spell id
        let mut pet = crate::pets::PetState::new(id, b"o".to_vec(), 5, 0, 0);
        pet.spell_id = 0;
        pet.order = crate::pets::PetOrder::Guard;
        s.entity.npcs.get_mut(&npc).unwrap().pet = Some(pet);
        s.quest_mob_set(npc, "SetPetSpellID", [321.0, 0.0, 0.0, 0.0]);
        assert_eq!(get(&s, npc, "GetPetSpellID"), Some(321.0));
        assert_eq!(get(&s, npc, "GetPetOrder"), Some(2.0));
        assert_eq!(get(&s, npc, "IsTargetLockPet"), Some(1.0));
        assert_eq!(get(&s, npc, "IsAnimation"), Some(0.0));
        assert_eq!(get(&s, npc, "IsTemporaryPet"), Some(0.0));
        // Mob::Charmed is IsCharmed: a charmed NPC, and a client an NPC charmed
        for key in ["Charmed", "IsCharmed"] {
            s.entity
                .npcs
                .get_mut(&npc)
                .unwrap()
                .pet
                .as_mut()
                .unwrap()
                .pet_type = 3;
            s.entity.clients.get_mut(&id).unwrap().charmed_by = Some(npc);
            assert_eq!(get(&s, npc, key), Some(1.0), "{key}");
            assert_eq!(get(&s, id, key), Some(1.0), "{key}");
            s.entity.npcs.get_mut(&npc).unwrap().pet = None;
            s.entity.clients.get_mut(&id).unwrap().charmed_by = None;
            assert_ne!(get(&s, npc, key), Some(1.0), "{key}");
            assert_ne!(get(&s, id, key), Some(1.0), "{key}");
            let pet = crate::pets::PetState::new(id, b"o".to_vec(), 5, 0, 0);
            s.entity.npcs.get_mut(&npc).unwrap().pet = Some(pet);
        }
    }

    #[test]
    fn mob_state_getters_use_the_zone_mob() {
        let (mut s, id) = server_with_npc([1.0, 2.0, 3.0, 64.0]);
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.mob.class_ = 1;
            n.mob.mana = 30;
            n.mob.max_mana = 60;
            n.mob.invisible = 2;
            n.wp.roamer = true;
            n.is_boat = true;
        }
        let g = |s: &Server, k: &str, a: f64, b: f64| s.quest_mob_get(id, k, [a, b]);
        assert_eq!(g(&s, "GetMana", 0.0, 0.0), Some(30.0));
        assert_eq!(g(&s, "GetManaRatio", 0.0, 0.0), Some(50.0));
        assert_eq!(g(&s, "GetInvisibleLevel", 0.0, 0.0), Some(2.0));
        assert_eq!(g(&s, "IsRoamer", 0.0, 0.0), Some(1.0));
        assert_eq!(g(&s, "IsBoat", 0.0, 0.0), Some(1.0));
        assert_eq!(g(&s, "IsWarriorClass", 0.0, 0.0), Some(1.0));
        assert_eq!(g(&s, "IsWisdomCasterClass", 0.0, 0.0), Some(0.0));
        assert_eq!(g(&s, "IsPureMeleeClass", 0.0, 0.0), Some(1.0));
        // a special ability set on the NPC, and one out of range
        s.quest_mob_op(
            id,
            eq_quest_lua::MobOp::SetSpecialAbility {
                ability: 5,
                level: 1,
            },
        );
        assert_eq!(g(&s, "GetSpecialAbility", 5.0, 0.0), Some(1.0));
        assert_eq!(g(&s, "GetSpecialAbility", 9999.0, 0.0), None);
        assert_eq!(
            s.quest_mob_get_str(id, "GetArchetypeName", [0.0; 2])
                .as_deref(),
            Some("Melee")
        );
        assert_eq!(
            s.quest_mob_get_str(id, "GetClassPlural", [0.0; 2])
                .as_deref(),
            Some("Warriors")
        );
        // GM classes are "Classes" and an unknown race is "Races"
        s.entity.npcs.get_mut(&id).unwrap().mob.class_ = 20;
        assert_eq!(
            s.quest_mob_get_str(id, "GetClassPlural", [0.0; 2])
                .as_deref(),
            Some("Classes")
        );
        assert_eq!(
            s.quest_mob_get_str(id, "GetRacePlural", [0.0; 2])
                .as_deref(),
            Some("Races")
        );
        // no pet, no owner
        assert_eq!(g(&s, "HasPet", 0.0, 0.0), Some(0.0));
        assert_eq!(g(&s, "HasOwner", 0.0, 0.0), Some(0.0));
        assert_eq!(g(&s, "GetPetType", 0.0, 0.0), Some(255.0));
    }

    #[tokio::test]
    async fn entity_list_aggro_calls_change_every_npcs_hate_list() {
        use eq_quest_lua::ListOp;
        let (mut s, id) = server_with_npc([0.0; 4]);
        let id2 = s.add_npc(Npc::new(
            s.entity.npcs[&id].npc_type.clone(),
            0,
            [0.0; 4],
            None,
        ));
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .combat
            .hate
            .add(77, 40, 0);
        s.entity
            .npcs
            .get_mut(&id2)
            .unwrap()
            .combat
            .hate
            .add(78, 5, 0);
        // the damage of the entry becomes twice the hate (upstream's quirk), another mob is untouched
        s.quest_list_op(ListOp::DoubleAggro(77)).await;
        assert_eq!(s.entity.npcs[&id].combat.hate.hate_of(77), 40);
        s.quest_list_op(ListOp::HalveAggro(77)).await;
        assert_eq!(s.entity.npcs[&id].combat.hate.hate_of(77), 20);
        assert!(!s.entity.npcs[&id2].combat.hate.contains(77));
        // (the new mob has to be one: `if (!pNewTarget) return`)
        s.quest_list_op(ListOp::ReplaceWithTarget { old: 77, new: 90 })
            .await;
        assert!(s.entity.npcs[&id].combat.hate.contains(77), "no such mob");
        s.quest_list_op(ListOp::ReplaceWithTarget {
            old: 77,
            new: u32::from(id2),
        })
        .await;
        assert!(!s.entity.npcs[&id].combat.hate.contains(77));
        // (`AddToHateList(new, 1, 0)`: the hate and the initial aggro bonus of a mob that was not on the list)
        let bonus = i64::from(s.rules.i("Aggro:InitialAggroBonus"));
        assert_eq!(s.entity.npcs[&id].combat.hate.hate_of(id2), 1 + bonus);
        s.quest_list_op(ListOp::RemoveFromHateLists(u32::from(id2)))
            .await;
        assert!(!s.entity.npcs[&id].combat.hate.contains(id2));
        assert!(s.entity.npcs[&id2].combat.hate.contains(78));
    }

    #[tokio::test]
    async fn client_money_crystal_and_list_calls() {
        let (mut s, _) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.pp.platinum = 5;
        c.pp.gold = 25;
        c.pp.silver = 300;
        c.pp.copper = 2500;
        c.pp.platinum_bank = 77;
        c.pp.binds[4].zone_id = 12;
        c.pp.points = 9;
        c.ip = 42;
        c.zone_flags.insert(30);
        c.zone_flags.insert(10);
        let mut book = [0xFFFF_FFFFu32; 720];
        book[3] = 200;
        c.pp.spell_book = book;
        let id = s.entity.add_client(c);
        let get = |s: &Server, k: &str, a: f64, b: f64| s.quest_mob_get(id, k, [a, b]);
        assert_eq!(get(&s, "GetMoney", 3.0, 0.0), Some(5.0));
        assert_eq!(get(&s, "GetMoney", 3.0, 1.0), Some(77.0));
        assert_eq!(get(&s, "GetMoney", 0.0, 3.0), Some(0.0));
        // 5 + 25 / 10 + 300 / 100 + 2500 / 1000
        assert_eq!(get(&s, "GetCarriedPlatinum", 0.0, 0.0), Some(12.0));
        assert_eq!(get(&s, "GetStartZone", 0.0, 0.0), Some(12.0));
        assert_eq!(get(&s, "GetSkillPoints", 0.0, 0.0), Some(9.0));
        assert_eq!(get(&s, "GetIP", 0.0, 0.0), Some(42.0));
        assert_eq!(get(&s, "GetSpellIDByBookSlot", 3.0, 0.0), Some(200.0));
        assert_eq!(get(&s, "GetBandolierItemID", 9.0, 0.0), Some(0.0));
        assert_eq!(s.quest_mob_get_list(id, "GetZoneFlags"), Some(vec![10, 30]));
        // no such spell is known to the zone: nothing is scribed
        assert_eq!(s.quest_mob_get_list(id, "GetScribedSpells"), Some(vec![]));
        // the setters: crystals and platinum
        s.quest_mob_set_async(id, "SetEbonCrystals", [8.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_set_async(id, "RemoveEbonCrystals", [3.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.currentEbonCrystals }, 5);
        s.quest_mob_set_async(id, "AddPlatinum", [4.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.platinum }, 9);
        s.quest_mob_set_async(id, "AddPVPPoints", [6.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.PVPCurrentPoints }, 6);
        // Client::AddPVPPoints ends with SendPVPStats. Before, the client was not told
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_PVPStats)
        );
        // Client::SetMaxHP through RestoreHealth: a dead client keeps its hit points. Before, it was healed
        s.entity.clients.get_mut(&id).unwrap().max_hp = 100;
        let max = 100;
        s.set_hp_and_send(id, 1);
        s.entity.clients.get_mut(&id).unwrap().combat.dead = true;
        s.quest_mob_set_async(id, "RestoreHealth", [0.0; 4]).await;
        assert_eq!(s.mob_hp(id).unwrap().0, 1);
        s.entity.clients.get_mut(&id).unwrap().combat.dead = false;
        s.quest_mob_set_async(id, "RestoreHealth", [0.0; 4]).await;
        assert_eq!(s.mob_hp(id).unwrap().0, max);
        s.quest_mob_set_async(id, "SetHunger", [123.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.hunger_level }, 123);
    }

    #[test]
    fn buff_slots_are_read_by_slot() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let (mut s, id) = server_with_npc([0.0; 4]);
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.mob.buffs.slots = vec![
                None,
                Some(Buff {
                    row: CharacterBuffs {
                        spell_id: 200,
                        caster_level: 33,
                        caster_name: "Bob".into(),
                        ticsremaining: 14,
                        persistent: 1,
                        ..Default::default()
                    },
                    caster: 55,
                }),
            ];
        }
        let g = |s: &Server, k: &str, slot: f64| s.quest_mob_get(id, k, [slot, 0.0]);
        assert_eq!(g(&s, "Buff:Max", 0.0), Some(2.0));
        assert_eq!(g(&s, "Buff:GetSpellID", 0.0), Some(65535.0));
        assert_eq!(g(&s, "Buff:GetSpellID", 1.0), Some(200.0));
        assert_eq!(g(&s, "Buff:GetCasterLevel", 1.0), Some(33.0));
        assert_eq!(g(&s, "Buff:GetCasterID", 1.0), Some(55.0));
        assert_eq!(g(&s, "Buff:GetTicsRemaining", 1.0), Some(14.0));
        assert_eq!(g(&s, "Buff:IsPersistentBuff", 1.0), Some(1.0));
        assert_eq!(g(&s, "Buff:IsCasterClient", 1.0), Some(0.0));
        assert_eq!(g(&s, "Buff:GetSpellID", 5.0), None);
        assert_eq!(
            s.quest_mob_get_str(id, "Buff:GetCasterName", [1.0, 0.0])
                .as_deref(),
            Some("Bob")
        );
        assert_eq!(g(&s, "GetBuffSlotFromType", 7.0), Some(-1.0));
    }

    #[test]
    fn group_and_raid_reads_use_the_group_id() {
        let (mut s, npc) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.name = b"Tester".to_vec();
        let id = s.entity.add_client(c);
        let mut g = crate::groups::Group::new(9, "tester".into());
        g.add_member("Tester".into(), 1, false);
        g.roles.main_tank = "Tester".into();
        g.roles.main_assist = "Tester".into();
        s.groups.groups.insert(9, g);
        let name = s.name_of(id);
        assert_eq!(name, "Tester");
        assert_eq!(
            s.quest_mob_get(0, "Group:GetLeader", [9.0, 0.0]),
            Some(f64::from(id))
        );
        // Group::GetMemberRole: assist 1 | tank 2 | leader 8 (names compared without case). Before, the role
        // byte was never set and every member read 0
        assert_eq!(
            s.quest_mob_get(0, "Group:GetMemberRole", [9.0, f64::from(id)]),
            Some(11.0)
        );
        assert_eq!(
            s.quest_mob_get(0, "Group:GetMemberRole", [9.0, f64::from(npc)]),
            Some(0.0)
        );
        assert_eq!(s.quest_mob_get(0, "Group:GetLeader", [10.0, 0.0]), None);
        assert_eq!(
            s.quest_mob_get_str(0, "Group:GetLeaderName", [9.0, 0.0])
                .as_deref(),
            Some("tester")
        );
        assert_eq!(
            s.quest_mob_get_str(0, "Group:MemberNames", [9.0, 0.0])
                .as_deref(),
            Some("Tester")
        );
        // Raid::GetLowestLevel: the lowest of the named member rows, 1000 for none
        let mut r = crate::raids::Raid::new(4, "tester");
        assert_eq!(s.raids.raids.insert(4, r.clone()).map(|_| ()), None::<()>);
        // eq.get_level: own 30, the group (Tester 30 + Other 35, rounded half up) 33, no raid yet
        s.entity.mob_mut(id).unwrap().level = 30;
        s.entity.clients.get_mut(&id).unwrap().pp.level2 = 7;
        let mut o = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        o.name = b"Other".to_vec();
        let other = s.entity.add_client(o);
        s.entity.mob_mut(other).unwrap().level = 35;
        s.groups
            .groups
            .get_mut(&9)
            .unwrap()
            .add_member("Other".into(), 2, false);
        // Group:GetTotalGroupDamage: the members' damage on the NPC's hate list, nobody else's
        {
            let h = &mut s.entity.npcs.get_mut(&npc).unwrap().combat.hate;
            h.add(id, 1, 50);
            h.add(other, 1, 20);
            h.add(999, 1, 99);
        }
        let dmg = |s: &Server, k: &str, g: f64| s.quest_mob_get(0, k, [g, f64::from(npc)]);
        assert_eq!(dmg(&s, "Group:GetTotalGroupDamage", 9.0), Some(70.0));
        assert_eq!(
            dmg(&s, "Group:GetTotalGroupDamage", 10.0),
            None,
            "no such group"
        );
        let lvl = |s: &Server, t: f64| s.quest_mob_get(id, "QuestGetLevel", [t, 0.0]);
        assert_eq!(
            [0.0, 1.0, 2.0, 3.0, 4.0, 5.0].map(|t| lvl(&s, t)),
            [30.0, 33.0, 0.0, 33.0, 7.0, 0.0].map(Some)
        );
        let low = |s: &Server| s.quest_mob_get(0, "Raid:GetLowestLevel", [4.0, 0.0]);
        assert_eq!(low(&s), Some(1000.0));
        for (name, level) in [("A", 40u8), ("B", 12), ("", 3)] {
            r.members.push(crate::raids::RaidMember {
                name: name.into(),
                level,
                ..Default::default()
            });
        }
        s.raids.raids.insert(4, r);
        assert_eq!(low(&s), Some(12.0));
        assert_eq!(
            dmg(&s, "Raid:GetTotalRaidDamage", 4.0),
            Some(0.0),
            "A and B are not here"
        );
        assert_eq!(s.quest_mob_get(0, "Raid:GetLowestLevel", [5.0, 0.0]), None);
    }

    #[test]
    fn client_posture_anon_and_horse_calls() {
        let (mut s, _) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        s.quest_mob_set(id, "Sit", [0.0; 4]);
        // a script's Sit changes how others see the client, not what it reported (IsSitting)
        assert_eq!(s.entity.clients[&id].combat.appearance, 1);
        assert!(!s.entity.clients[&id].combat.sitting());
        let info = s.client_info(&s.entity.clients[&id]);
        assert_eq!((info.appearance, info.posture), (1, 0));
        s.quest_mob_set(id, "Stand", [0.0; 4]);
        assert_eq!(s.entity.clients[&id].combat.appearance, 0);
        s.quest_mob_set(id, "SetAnon", [2.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.entity.clients[&id].pp.anon, 2);
        s.quest_mob_set(id, "SetHorseId", [77.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.entity.clients[&id].horse_id, 77);
        // Freeze goes out as the animation to the clients
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.quest_mob_set(id, "Freeze", [0.0; 4]);
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_SpawnAppearance)
        );
    }

    #[test]
    fn look_restore_and_unstun_calls() {
        let (mut s, nid) = server_with_npc([0.0; 4]);
        s.quest_mob_set(nid, "ChangeHairColor", [9.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(nid, "ChangeDrakkinTattoo", [4.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(nid, "ChangeHelmTexture", [3.0, 0.0, 0.0, 0.0]);
        let n = &s.entity.npcs[&nid];
        assert_eq!(
            (
                n.npc_type.haircolor,
                n.npc_type.drakkin_tattoo,
                n.helmtexture
            ),
            (9, 4, 3)
        );
        // Gate: an NPC goes back to its spawn point
        let sp = s.entity.npcs[&nid].spawn_point;
        s.entity.npcs.get_mut(&nid).unwrap().position = [sp[0] + 50.0, sp[1], sp[2], sp[3]];
        s.quest_mob_set(nid, "Gate", [0.0; 4]);
        assert_eq!(s.entity.npcs[&nid].position[0], sp[0]);
        // mana and HP restores
        // SetMana runs CalcMaxMana first: a caster class with a +100 spell mana bonus
        {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.class_ = 12;
            n.mob.buffs.stats.mana = 100;
        }
        s.npc_refresh_max_mana(nid);
        let max_mana = s.entity.npcs[&nid].mob.max_mana;
        assert!(max_mana >= 100);
        s.quest_mob_set(nid, "SetMana", [100_000.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.entity.npcs[&nid].mob.mana, max_mana);
        s.quest_mob_set(nid, "SetMana", [-5.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.entity.npcs[&nid].mob.mana, 0);
        s.quest_mob_set(nid, "RestoreMana", [0.0; 4]);
        assert_eq!(s.entity.npcs[&nid].mob.mana, max_mana);
        let max = s.entity.npcs[&nid].max_hp;
        s.entity.npcs.get_mut(&nid).unwrap().current_hp = 1;
        s.quest_mob_set(nid, "RestoreHealth", [0.0; 4]);
        assert_eq!(s.entity.npcs[&nid].current_hp, max);
        // UnStun ends a running stun
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .mob
            .combat
            .stun
            .start(60_000);
        assert!(s.entity.npcs[&nid].mob.combat.stun.is_active());
        s.quest_mob_set(nid, "UnStun", [0.0; 4]);
        assert!(!s.entity.npcs[&nid].mob.combat.stun.is_active());
    }

    /// NPC::SpellFocusDMG / SpellFocusHeal change the spell damage and heals, GetScore rates the NPC
    #[test]
    fn npc_spell_focus_and_score() {
        let (mut s, id) = server_with_npc([0.0; 4]);
        let get = |s: &Server, k: &str| s.quest_mob_get(id, k, [0.0; 2]);
        assert_eq!(get(&s, "GetSpellFocusDMG"), Some(0.0));
        s.quest_mob_set(id, "SetSpellFocusDMG", [25.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetSpellFocusHeal", [-10.0, 0.0, 0.0, 0.0]);
        assert_eq!(get(&s, "GetSpellFocusDMG"), Some(25.0));
        assert_eq!(get(&s, "GetSpellFocusHeal"), Some(-10.0));
        // the damage and the heal of the NPC caster change by the focus percent
        assert_eq!(s.npc_spell_scale(id, 100), 125);
        assert_eq!(s.npc_heal_scale(id, 100), 90);
        assert_eq!(s.npc_spell_scale(999, 100), 100, "not an NPC");
        // level 10, 100 hp: minx ceil(10 - 1 - 1) = 8, nothing else; a spell list adds 1 below level 16
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.level = 10;
            n.max_hp = 100;
        }
        assert_eq!(get(&s, "GetScore"), Some(8.0));
        let n = s.entity.npcs.get_mut(&id).unwrap();
        Arc::make_mut(&mut n.npc_type).npc_spells_id = 20;
        assert_eq!(get(&s, "GetScore"), Some(9.0));
        // a tough one: level 50, hp over the base (5), enrage and flurry (2), the spell list (floor(50 / 15) = 3)
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.level = 50;
        n.max_hp = 100_000;
        n.ai.special[2] = 1;
        n.ai.special[5] = 1;
        assert_eq!(
            get(&s, "GetScore"),
            Some(f64::from(ceil_minx_50() + 5 + 2 + 3))
        );
    }

    /// level 50: ceil(((50 - 5.0) - 1.0) - ((50 - 45.0) / 2.0))
    fn ceil_minx_50() -> i32 {
        (((50.0f64 - 5.0) - 1.0) - ((50.0 - 45.0) / 2.0)).ceil() as i32
    }

    /// `Lua_NPC::AddAISpellEffect` passes `apply_bonus`, so `CalcBonuses` runs and a vulnerability counts at once;
    /// removing the row leaves `Vulnerability_Mod` as it was, and no other effect of the list reaches the bonuses
    /// (Mob::ApplySpellsBonuses, bonuses.cpp). Before, a haste (SE 11) counted and a vulnerability did not.
    #[test]
    fn a_scripted_ai_spell_effect_counts_at_once() {
        let (mut s, id) = server_with_npc([0.0; 4]);
        let state = |s: &Server| {
            let m = &s.entity.npcs[&id].mob;
            (m.buffs.stats.haste, m.vulnerability_mod[2])
        };
        s.quest_mob_set(id, "AddAISpellEffect", [11.0, 150.0, 0.0, 0.0]);
        s.quest_mob_set(id, "AddAISpellEffect", [296.0, 30.0, 2.0, 0.0]);
        assert_eq!(state(&s), (0, 30));
        s.quest_mob_set(id, "RemoveAISpellEffect", [296.0, 0.0, 0.0, 0.0]);
        assert_eq!(state(&s), (0, 30));
    }

    /// `Lua_Mob::HasTwoHanderEquipped` of an NPC with a two hander. Before, false.
    #[test]
    fn an_npc_knows_it_holds_a_two_hander() {
        let (mut s, id) = server_with_npc([0.0; 4]);
        let has = |s: &Server| s.quest_mob_get(id, "HasTwoHanderEquipped", [0.0; 2]);
        assert_eq!(has(&s), Some(0.0));
        s.entity.npcs.get_mut(&id).unwrap().equipment[13] =
            Some(crate::item_instance::test_item(1, |d| d.ItemType = 4));
        assert_eq!(has(&s), Some(1.0));
    }

    #[test]
    fn npc_ai_spell_effects_special_abilities_and_scales() {
        let (mut s, id) = server_with_npc([0.0; 4]);
        let has = |s: &Server, e: f64| s.quest_mob_get(id, "HasAISpellEffect", [e, 0.0]);
        assert_eq!(has(&s, 5.0), Some(0.0));
        s.quest_mob_set(id, "AddAISpellEffect", [5.0, 10.0, 20.0, 30.0]);
        s.quest_mob_set(id, "AddAISpellEffect", [0.0, 1.0, 1.0, 1.0]);
        assert_eq!(s.entity.npcs[&id].spell_effects, vec![(5, 10, 20, 30)]);
        assert_eq!(has(&s, 5.0), Some(1.0));
        s.quest_mob_set(id, "RemoveAISpellEffect", [5.0, 0.0, 0.0, 0.0]);
        assert_eq!(has(&s, 5.0), Some(0.0));
        assert_eq!(
            s.quest_mob_get(id, "HasSpecialAbilities", [0.0; 2]),
            Some(0.0)
        );
        s.entity.npcs.get_mut(&id).unwrap().ai.special[0] = 1;
        assert_eq!(
            s.quest_mob_get(id, "HasSpecialAbilities", [0.0; 2]),
            Some(1.0)
        );
        s.quest_mob_set(id, "SetSp2", [77.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.entity.npcs[&id].spawn_group_id, 77);
        // NPC::pet_spell_id belongs to every NPC, not only to a pet
        assert_eq!(s.quest_mob_get(id, "GetPetSpellID", [0.0; 2]), Some(0.0));
        s.quest_mob_set(id, "SetPetSpellID", [55.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.quest_mob_get(id, "GetPetSpellID", [0.0; 2]), Some(55.0));
        assert_eq!(s.quest_mob_get(id, "GetSpellScale", [0.0; 2]), Some(0.0));
    }

    #[tokio::test]
    async fn leave_group_disbands_a_pair() {
        let (mut s, _) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.name = b"Tester".to_vec();
        let id = s.entity.add_client(c);
        let mut g = crate::groups::Group::new(9, "Tester".into());
        g.add_member("Tester".into(), 1, false);
        g.add_member("Other".into(), 1, false);
        s.groups.groups.insert(9, g);
        assert!(s.groups.get_group(9).is_some());
        s.quest_mob_set_async(id, "LeaveGroup", [0.0; 4]).await;
        assert!(s.groups.get_group(9).is_none());
    }

    #[tokio::test]
    async fn kick_and_world_kick_end_the_client() {
        let (mut s, _) = server_with_npc([0.0; 4]);
        let a = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let ida = s.entity.add_client(a);
        let b = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let idb = s.entity.add_client(b);
        s.quest_mob_set_async(ida, "Kick", [0.0; 4]).await;
        s.quest_mob_set_async(idb, "WorldKick", [0.0; 4]).await;
        for id in [ida, idb] {
            assert_eq!(
                s.entity.clients[&id].client_state,
                crate::client::ClientState::Kicked
            );
        }
    }

    #[tokio::test]
    async fn client_aa_points_start_zone_and_hide_calls() {
        let (mut s, _) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.pp.aapoints = 4;
        c.pp.binds[4].zone_id = 12;
        let id = s.entity.add_client(c);
        s.quest_mob_set_async(id, "SetAAPoints", [9.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.aapoints }, 9);
        s.quest_mob_set_async(id, "SetAAPoints", [2.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.aapoints }, 2);
        // zone 0 clears the home city
        s.quest_mob_set_async(id, "SetStartZone", [0.0; 4]).await;
        assert_eq!({ s.entity.clients[&id].pp.binds[4].zone_id }, 0);
        s.quest_mob_set_async(id, "SetHideMe", [1.0, 0.0, 0.0, 0.0])
            .await;
        assert!(s.entity.clients[&id].gm_hide_me);
        // SetTint(chest slot 17, color): the chest's material slot (1); a slot with no material is ignored
        s.quest_mob_set_async(id, "SetTint", [17.0, 0x00aa_bbcc as f64, 0.0, 0.0])
            .await;
        assert_eq!(
            { s.entity.clients[&id].pp.item_tint.Slot[1].Color },
            0x00aa_bbcc
        );
        s.quest_mob_set_async(id, "SetTint", [23.0, 5.0, 0.0, 0.0])
            .await;
        s.quest_mob_set_async(id, "Undye", [0.0; 4]).await;
        assert_eq!({ s.entity.clients[&id].pp.item_tint.Slot[1].Color }, 0);
        // languages: set, then raised by 1 (the default) and capped at 100
        s.quest_mob_set_async(id, "SetLanguageSkill", [3.0, 99.0, 0.0, 0.0])
            .await;
        assert_eq!(s.entity.clients[&id].pp.languages[3], 99);
        s.quest_mob_set_async(id, "IncreaseLanguageSkill", [3.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_set_async(id, "IncreaseLanguageSkill", [3.0, 5.0, 0.0, 0.0])
            .await;
        assert_eq!(s.entity.clients[&id].pp.languages[3], 100);
        // a language out of range changes nothing
        s.quest_mob_set_async(id, "SetLanguageSkill", [200.0, 5.0, 0.0, 0.0])
            .await;
    }

    #[tokio::test]
    async fn client_spell_book_and_gem_calls() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, _) = server_with_npc([0.0; 4]);
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 10);
        sp.formula.effect_id = [254; 12];
        sp.formula.skill = 24;
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.pp.spell_book = [u32::MAX; crate::zonedb::SPELLBOOK_SIZE];
        c.pp.mem_spells = [u32::MAX; 12];
        let id = s.entity.add_client(c);
        let set = |k| (id, k, [10.0, 4.0, 0.0, 0.0]);
        let (i, k, a) = set("ScribeSpell");
        s.quest_mob_set_async(i, k, a).await;
        assert_eq!({ s.entity.clients[&id].pp.spell_book }[4], 10);
        let (i, k, a) = set("MemSpell");
        s.quest_mob_set_async(i, k, a).await;
        assert_eq!({ s.entity.clients[&id].pp.mem_spells }[4], 10);
        s.quest_mob_set_async(id, "UnmemSpellBySpellID", [10.0; 4])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.mem_spells }[4], u32::MAX);
        s.quest_mob_set_async(id, "UnscribeSpellBySpellID", [10.0; 4])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.spell_book }[4], u32::MAX);
        // disciplines: trained into the first free slot, untrained by spell id, then all
        s.quest_mob_set_async(id, "TrainDiscBySpellID", [10.0; 4])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.disciplines.values }[0], 10);
        s.quest_mob_set_async(id, "UntrainDiscBySpellID", [10.0; 4])
            .await;
        assert_eq!({ s.entity.clients[&id].pp.disciplines.values }[0], 0);
        // CheckSpecializeIncrease: an evocation spell raises Specialize Evocation (47) under its cap
        let (class, level) = (s.entity.clients[&id].class_, s.entity.clients[&id].level);
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((class, level, 47), 10);
        // the raise is a chance roll (about 25% at skill 0): try until it lands
        for _ in 0..500 {
            if { s.entity.clients[&id].pp.skills }[47] != 0 {
                break;
            }
            s.quest_mob_set(id, "CheckSpecializeIncrease", [10.0, 0.0, 0.0, 0.0]);
        }
        assert_eq!({ s.entity.clients[&id].pp.skills }[47], 1);
        s.quest_mob_set_async(id, "TrainDiscBySpellID", [11.0; 4])
            .await;
        s.quest_mob_set_async(id, "UntrainDiscAll", [0.0; 4]).await;
        assert_eq!({ s.entity.clients[&id].pp.disciplines.values }[0], 0);
        // out of range slots change nothing
        s.quest_mob_set_async(id, "MemSpell", [10.0, 99.0, 0.0, 0.0])
            .await;
        s.quest_mob_set_async(id, "UnscribeSpellAll", [0.0; 4])
            .await;
    }
}
