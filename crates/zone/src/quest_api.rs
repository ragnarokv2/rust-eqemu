//! The zone side of the broader Lua API (`eq-quest-lua`'s `api.rs`): the entity snapshot a script
//! reads and the zone changes it asks for (`HostAction`). Applied from `quest_flush`.

use std::collections::HashMap;
use std::sync::Arc;

use eq_rof2::ops::OP_ClientUpdate;

use crate::Server;
use crate::client_packet::heap;
use crate::loot::Coin;
use crate::npc::Npc;
use crate::quest::{EntInfo, EntKind, Event, HostAction, Snapshot};
use crate::{log, pod};

/// `MobInfo::state` of a mob: the bits scripts read with `Mob:IsRooted()` and friends.
fn mob_state_bits(b: &crate::buffs::Buffs, stunned: bool, fleeing: bool, enraged: bool) -> u32 {
    use eq_quest_lua::{
        STATE_AMNESIAC, STATE_DIVINE_AURA, STATE_ENRAGED, STATE_FEARED, STATE_MEZZED, STATE_ROOTED,
        STATE_SILENCED, STATE_STUNNED,
    };
    [
        (b.rooted, STATE_ROOTED),
        (stunned, STATE_STUNNED),
        // Mob::IsFeared: `spellbonuses.IsFeared || flee_mode`
        (b.feared || fleeing, STATE_FEARED),
        (b.mezzed, STATE_MEZZED),
        (b.silenced, STATE_SILENCED),
        (b.amnesiac, STATE_AMNESIAC),
        (b.divine_aura, STATE_DIVINE_AURA),
        (enraged, STATE_ENRAGED),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .fold(0, |acc, (_, bit)| acc | bit)
}

/// An NPC `eq.spawn2` has promised and the zone has not made yet, when its type cannot be read
/// (`ThreadHost::spawn_slot` else makes the info from the type, `push` adds its position).
// shortcut: what a script reads until the event returns is the type's, without the number the zone adds to the name,
// the level roll, the loot, and what the script itself set on it; make the NPC at once if a script needs those
pub(crate) fn pending_npc_info(npc_type: u32) -> EntInfo {
    EntInfo {
        kind: Some(EntKind::Npc),
        npc_type_id: npc_type,
        ..Default::default()
    }
}

impl Server {
    /// `Client::GetSTR` .. `GetCHA`: the stat as `CalcSTR` .. `CalcCHA` left it (base, items, spells, AAs,
    /// capped)
    pub(crate) fn lua_client_stat(&self, client: u16, stat: usize) -> i32 {
        let Some(c) = self.entity.clients.get(&client) else {
            return 0;
        };
        // worked out now: a buff does not refresh `vitals.stats`
        let m = Box::new(crate::combat::client_mob(c, &self.combat_data, &self.rules));
        [m.str, m.sta, m.dex, m.agi, m.int, m.wis, m.cha]
            .get(stat)
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn quest_rules(&self) -> HashMap<String, String> {
        self.rules.texts()
    }

    pub(crate) fn npc_info(&self, n: &Npc) -> EntInfo {
        EntInfo {
            kind: Some(EntKind::Npc),
            name: String::from_utf8_lossy(&n.name).into_owned(),
            hp: n.current_hp,
            max_hp: n.max_hp,
            level: i32::from(n.level),
            npc_type_id: n.npc_type.npc_id,
            type_name: n.npc_type.name.clone(),
            pos: n.position,
            spawn_point: n.spawn_point,
            race: n.race,
            class: n.class_,
            gender: n.gender,
            base_gender: n.npc_type.gender,
            bodytype: n.bodytype,
            size: n.size,
            deity: n.npc_type.deity,
            base_race: n.npc_type.race,
            engaged: n.is_engaged(),
            resumed_from_suspend: n.resumed_from_suspend,
            target: u32::from(n.combat.target.unwrap_or(0)),
            hate_list: n.combat.hate.ids().map(u32::from).collect(),
            loot: n
                .loot_items
                .iter()
                .map(|i| (i.item_id, i.lootslot))
                .collect(),
            loot_charges: n.loot_items.iter().map(|i| i.charges).collect(),
            loottable_id: n.npc_type.loottable_id,
            hate_entries: n
                .combat
                .hate
                .entries()
                .map(|(i, d, h)| (u32::from(i), d, h))
                .collect(),
            grid: n.wp.grid,
            cur_wp: n.wp.current,
            cur_wp_id: n.wp.cur_wp,
            texture: n.texture,
            lastname: String::from_utf8_lossy(&crate::pod::cstr_u8(&n.lastname)).into_owned(),
            bot_id: n.bot.as_deref().map_or(0, |b| b.bot_id),
            bot_owner_character_id: n.bot.as_deref().map_or(0, |b| b.owner_character_id),
            bot_expansion_bitmask: n.bot.as_deref().map_or(0, |b| self.bot_expansions(b)),
            // a bot's worn items as `Bot::GetInv()` holds them (the Lua `Inventory` reads of a bot)
            slot_items: n.bot.as_deref().map_or_else(Vec::new, |b| {
                let mut v: Vec<_> = b
                    .worn
                    .iter()
                    .map(|w| {
                        (
                            w.slot,
                            w.item.ID,
                            w.inst.as_ref().map_or([0; 6], |i| i.augment_ids()),
                        )
                    })
                    .collect();
                v.sort_by_key(|s| s.0);
                v
            }),
            equipped: n.bot.as_deref().map_or_else(Vec::new, |b| {
                b.worn
                    .iter()
                    .filter(|w| {
                        (crate::inventory_profile::invslot::EQUIPMENT_BEGIN
                            ..=crate::inventory_profile::invslot::EQUIPMENT_END)
                            .contains(&w.slot)
                    })
                    .map(|w| w.item.ID)
                    .collect()
            }),
            eyes: [n.npc_type.eyecolor1, n.npc_type.eyecolor2],
            beard: n.npc_type.beard,
            drakkin: [
                n.npc_type.drakkin_heritage,
                n.npc_type.drakkin_tattoo,
                n.npc_type.drakkin_details,
            ],
            running: n.is_running,
            look: [
                n.npc_type.haircolor,
                n.npc_type.hairstyle,
                n.npc_type.beardcolor,
                n.npc_type.luclinface,
            ],
            helmtexture: n.helmtexture,
            follow_id: u32::from(n.follow_id),
            cur_wp_pause: n.wp.cur_wp_pause,
            spawn_group_id: n.spawn_group_id,
            invul: n.invulnerable,
            // NPC::GetCopper / GetSilver / GetGold / GetPlatinum: the coin it carries as loot
            coin: [
                n.loot_coin.copper,
                n.loot_coin.silver,
                n.loot_coin.gold,
                n.loot_coin.platinum,
            ],
            nimbus: n.combat.nimbus,
            casting: n.casting.is_casting(),
            state: mob_state_bits(
                &n.buffs,
                n.combat.stun.is_active(),
                n.ai.is_feared(),
                n.combat.enraged,
            ) | if n.perma_rooted {
                // Mob::IsRooted() is `rooted || permarooted`
                eq_quest_lua::STATE_ROOTED
            } else {
                0
            } | if n.combat.melee_disabled {
                eq_quest_lua::STATE_MELEE_DISABLED
            } else {
                0
            },
            appearance: n.appearance,
            // `Merc::IsSitting` (merc.cpp:3914): a moving merc is neither sitting nor standing
            posture: if n.merc.is_some() && n.moving && n.appearance == crate::npc::EA_SITTING {
                u8::MAX
            } else {
                n.appearance
            },
            // `Mob::GetOwnerID` (`ownerid`): a pet's, charmed NPC's or merc's owner, while it is there. A swarm
            // pet has none (`GetOwner` asks its swarm info).
            owner: n
                .pet
                .as_ref()
                .filter(|_| !n.is_swarm_pet())
                .map(|p| p.owner)
                .or_else(|| n.merc.as_deref().map(|m| m.owner))
                .filter(|&o| self.mob_exists(o))
                .map_or(0, u32::from),
            // (`Bot::IsPet()` is false, bot.h:325)
            is_pet: self.mob_has_owner(n.id) && n.merc.is_none() && n.bot.is_none(),
            // a merc's group (Lua_Merc::GetGroup)
            group_id: (n.merc.is_some() || n.bot.is_some())
                .then_some(())
                .map_or(0, |()| {
                    self.groups
                        .get_group_by_client_name(&String::from_utf8_lossy(
                            &crate::chat::clean_mob_name(&n.name),
                        ))
                        .map_or(0, |g| g.id)
                }),
            group_members: (n.merc.is_some() || n.bot.is_some()).then_some(()).map_or(
                vec![],
                |()| {
                    self.groups
                        .get_group_by_client_name(&String::from_utf8_lossy(
                            &crate::chat::clean_mob_name(&n.name),
                        ))
                        .map(|g| {
                            g.members
                                .iter()
                                .map(|m| {
                                    self.entity.by_name(m.name.as_bytes()).map_or_else(
                                        || {
                                            // a merc member is an NPC of the zone
                                            self.entity
                                                .npcs
                                                .iter()
                                                .find(|(_, o)| {
                                                    (o.merc.is_some() || o.bot.is_some())
                                                        && crate::chat::clean_mob_name(&o.name)
                                                            .eq_ignore_ascii_case(m.name.as_bytes())
                                                })
                                                .map_or(0, |(i, _)| u32::from(*i))
                                        },
                                        u32::from,
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                },
            ),
            npc_stats: {
                let c = &n.npc_type.combat;
                let r = |i: usize| c.resists.get(i).copied().unwrap_or(0) as f32;
                vec![
                    ("ac", c.ac as f32),
                    ("atk", c.atk as f32),
                    ("str", c.strength as f32),
                    ("sta", c.stamina as f32),
                    ("wis", c.wisdom as f32),
                    ("cha", c.charisma as f32),
                    ("agi", c.agility as f32),
                    ("dex", c.dexterity as f32),
                    ("int", c.intelligence as f32),
                    ("_int", c.intelligence as f32),
                    ("accuracy", c.accuracy as f32),
                    ("avoidance", c.avoidance as f32),
                    ("mr", r(0)),
                    ("fr", r(1)),
                    ("cr", r(2)),
                    ("pr", r(3)),
                    ("dr", r(4)),
                    ("cor", r(5)),
                    ("phr", r(6)),
                    ("min_hit", c.min_damage as f32),
                    ("max_hit", c.max_damage as f32),
                    ("attack_count", f32::from(c.attack_count)),
                    ("attack_speed", c.attack_speed),
                    ("attack_delay", c.attack_delay as f32),
                    ("runspeed", n.npc_type.runspeed),
                    ("max_hp", n.npc_type.max_hp as f32),
                    // NPC::GetNPCStat's other names: the level is the ORIGINAL one (modify_npc_stat's "level"
                    // changes the live level only)
                    ("max_mana", c.mana as f32),
                    ("trackable", f32::from(u8::from(n.npc_type.trackable))),
                    ("see_invis", f32::from(n.npc_type.see_invis)),
                    ("see_invis_undead", f32::from(n.npc_type.see_invis_undead)),
                    ("see_hide", f32::from(n.npc_type.see_hide)),
                    ("see_improved_hide", f32::from(n.npc_type.see_improved_hide)),
                    ("hp_regen", c.hp_regen as f32),
                    ("hp_regen_per_second", c.hp_regen_per_second as f32),
                    ("mana_regen", c.mana_regen as f32),
                    ("level", f32::from(n.npc_type.level)),
                    ("aggro", n.npc_type.aggroradius as f32),
                    ("assist", n.npc_type.assistradius as f32),
                    ("slow_mitigation", c.slow_mitigation as f32),
                    ("loottable_id", n.npc_type.loottable_id as f32),
                    ("healscale", c.heal_scale),
                    ("spellscale", c.spell_scale),
                    ("npc_spells_id", n.npc_type.npc_spells_id as f32),
                    (
                        "npc_spells_effects_id",
                        n.npc_type.npc_spells_effects_id as f32,
                    ),
                    ("heroic_strikethrough", c.heroic_strikethrough as f32),
                    (
                        "keeps_sold_items",
                        f32::from(u8::from(n.npc_type.keeps_sold_items)),
                    ),
                    ("charm_ac", c.charm_ac as f32),
                    ("charm_min_hit", c.charm_min_dmg as f32),
                    ("charm_max_hit", c.charm_max_dmg as f32),
                    ("charm_attack_delay", c.charm_attack_delay as f32),
                    ("charm_accuracy", c.charm_accuracy_rating as f32),
                    ("charm_avoidance", c.charm_avoidance_rating as f32),
                    ("charm_atk", c.charm_atk as f32),
                ]
            },
            buffs: n
                .buffs
                .slots
                .iter()
                .flatten()
                .map(|b| (b.row.spell_id, b.caster))
                .collect(),
            spawn_point_id: n.spawn2_id,
            guard_point: n.guard_point,
            taunting: n.is_taunting(),
            // NPC::GetPrimaryFaction: the npc_faction row's primary faction (a non-positive id is its own)
            primary_faction: self.combat_data.primary_faction(n.npc_type.combat.faction),
            ..Default::default()
        }
    }

    /// shortcut: a charmed player's `IsPet()` is false here (the info has no `is_pet` for a client), where C++ gives true through `HasOwner()` (mob.h:1095)
    pub(crate) fn client_info(&self, c: &crate::client::Client) -> EntInfo {
        let mut items = vec![];
        for (_, inst) in c.items.inv.top_items() {
            items.push(inst.id());
            items.extend(inst.contents.values().map(|i| i.id()));
        }
        EntInfo {
            kind: Some(EntKind::Client),
            name: String::from_utf8_lossy(&c.name).into_owned(),
            hp: c.combat_hp(),
            max_hp: c.max_hp,
            level: i32::from(c.level),
            pos: c.position,
            race: c.race,
            class: c.class_,
            gender: c.gender,
            base_gender: c.pp.gender as u8,
            deity: c.pp.deity,
            base_race: c.pp.race as u16,
            target: u32::from(c.combat.target.unwrap_or(0)),
            // the NPC that charmed the player
            owner: c
                .charmed_by
                .filter(|&o| self.mob_exists(o))
                .map_or(0, u32::from),
            account_id: c.account_id,
            account_name: String::from_utf8_lossy(&crate::pod::cstr_u8(&c.account_name))
                .into_owned(),
            character_id: c.character_id,
            gm: c.pp.gm != 0,
            admin: i32::from(c.admin),
            feigned: c.combat.feigned,
            pvp: c.get_pvp(),
            char_factions: c.combat.factions.iter().map(|(k, v)| (*k, *v)).collect(),
            class_mask: c.class_mask,
            guild_id: c.guild_id,
            look: [c.pp.haircolor, c.pp.hairstyle, c.pp.beardcolor, c.pp.face],
            lastname: String::from_utf8_lossy(&crate::pod::cstr_u8(&c.lastname)).into_owned(),
            eyes: [c.pp.eyecolor1, c.pp.eyecolor2],
            beard: c.pp.beard,
            drakkin: [
                c.pp.drakkin_heritage,
                c.pp.drakkin_tattoo,
                c.pp.drakkin_details,
            ],
            aa_spent: c.pp.aapoints_spent,
            deity_bitmask: crate::item_data::deity_bitmask(c.pp.deity),
            race_bit: crate::item_data::player_race_bit(c.pp.race as u16),
            coin: [
                c.pp.copper.max(0) as u32,
                c.pp.silver.max(0) as u32,
                c.pp.gold.max(0) as u32,
                c.pp.platinum.max(0) as u32,
            ],
            invul: c.gminvul,
            carried_money: c.get_carried_money(),
            all_money: {
                // Client::GetAllMoney: carried, bank, cursor and the shared bank
                let v = |x: i32| u64::from(x.max(0) as u32);
                c.get_carried_money()
                    + v(c.pp.copper_bank)
                    + v(c.pp.silver_bank) * 10
                    + v(c.pp.gold_bank) * 100
                    + v(c.pp.platinum_bank) * 1000
                    + v(c.pp.copper_cursor)
                    + v(c.pp.silver_cursor) * 10
                    + v(c.pp.gold_cursor) * 100
                    + v(c.pp.platinum_cursor) * 1000
                    + v(c.pp.platinum_shared) * 1000
            },
            max_mana: c.max_mana,
            max_end: c.max_end,
            // a client's `Mob::size` is its race's size (`GetSize`), its textures are 0xFF (no armor texture drawn)
            // and its body type is humanoid (differential run, DIFF_QUEST.md)
            size: c.mob.size,
            texture: 255,
            helmtexture: 255,
            bodytype: 1,
            items,
            tasks_active: c
                .tasks
                .all_active_tasks()
                .iter()
                .map(|t| t.task_id)
                .collect(),
            task_activities_active: c
                .tasks
                .all_active_tasks()
                .iter()
                .flat_map(|t| {
                    let n = self
                        .tasks
                        .get_task(t.task_id)
                        .map_or(0, |d| d.activities.len());
                    t.activity
                        .iter()
                        .take(n)
                        .enumerate()
                        .filter(|(_, a)| a.activity_state == crate::tasks::ActivityState::Active)
                        .map(|(i, _)| (t.task_id, i as u32))
                        .collect::<Vec<_>>()
                })
                .collect(),
            // Client::IsTaskCompleted: none without TaskSystem:RecordCompletedTasks; the
            // completed shared tasks too
            tasks_completed: if self.rules.b("TaskSystem:RecordCompletedTasks") {
                c.tasks
                    .completed_tasks
                    .iter()
                    .map(|t| t.task_id)
                    .chain(c.tasks.completed_shared_tasks.iter().copied())
                    .collect()
            } else {
                vec![]
            },
            slot_items: {
                let mut v = vec![];
                // GetItem(slotCursor) is the queue's front: the items behind it have no slot
                let mut cursor_seen = false;
                for (slot, inst) in c.items.inv.top_items() {
                    if slot == crate::inventory_profile::invslot::slotCursor
                        && std::mem::replace(&mut cursor_seen, true)
                    {
                        continue;
                    }
                    v.push((slot, inst.id(), inst.augment_ids()));
                    for (idx, sub) in &inst.contents {
                        let s =
                            crate::inventory_profile::InventoryProfile::calc_slot_id2(slot, *idx);
                        if s >= 0 {
                            v.push((s, sub.id(), sub.augment_ids()));
                        }
                    }
                }
                v.sort_by_key(|s| s.0);
                v
            },
            equipped: (crate::inventory_profile::invslot::EQUIPMENT_BEGIN
                ..=crate::inventory_profile::invslot::EQUIPMENT_END)
                .filter_map(|s| c.items.inv.get(s).map(|i| i.id()))
                .collect(),
            skills: { c.pp.skills }.to_vec(),
            languages: { c.pp.languages }.to_vec(),
            zone_flags: c.zone_flags.iter().copied().collect(),
            casting: c.casting.is_casting(),
            nimbus: c.combat.nimbus,
            state: mob_state_bits(&c.buffs, c.combat.stun.is_active(), false, c.combat.enraged)
                | [
                    (c.combat.melee_disabled, eq_quest_lua::STATE_MELEE_DISABLED),
                    (c.combat.dead, eq_quest_lua::STATE_DEAD),
                    (c.is_ld(), eq_quest_lua::STATE_LINKDEAD),
                    (c.is_in_a_guild(), eq_quest_lua::STATE_IN_GUILD),
                    (c.dueling, eq_quest_lua::STATE_DUELING),
                    (c.exp_enabled, eq_quest_lua::STATE_EXP_ENABLED),
                    (c.combat.auto_attack, eq_quest_lua::STATE_AUTO_ATTACK),
                ]
                .into_iter()
                .filter(|(on, _)| *on)
                .fold(0, |acc, (_, bit)| acc | bit),
            guild_rank: c.guildrank,
            weight: c.vitals.weight,
            hunger: c.pp.hunger_level,
            thirst: c.pp.thirst_level,
            appearance: c.combat.appearance,
            posture: c.combat.playeraction,
            buffs: c
                .buffs
                .slots
                .iter()
                .flatten()
                .map(|b| (b.row.spell_id, b.caster))
                .collect(),
            group_id: self
                .groups
                .get_group_by_char_id(c.character_id)
                .map_or(0, |g| g.id),
            raid_id: self
                .raids
                .by_member(&String::from_utf8_lossy(&c.name))
                .map_or(0, |r| r.id),
            raid_members: self
                .raids
                .by_member(&String::from_utf8_lossy(&c.name))
                .map(|r| {
                    r.members
                        .iter()
                        .map(|m| {
                            (
                                m.name.clone(),
                                self.entity.by_char_id(m.character_id).map_or(0, u32::from),
                                m.group,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            group_members: self
                .groups
                .get_group_by_char_id(c.character_id)
                .map(|g| {
                    g.members
                        .iter()
                        .map(|m| self.entity.by_char_id(m.character_id).map_or(0, u32::from))
                        .collect()
                })
                .unwrap_or_default(),
            ..Default::default()
        }
    }

    /// A corpse as scripts see it: its name, position, whose it is, and what Mob keeps of the dead.
    pub(crate) fn corpse_info(&self, c: &crate::death::Corpse) -> EntInfo {
        let sp = &c.spawn.spawn;
        let base = (c.loot.race, c.loot.gender);
        let (race, gender) = c.loot.illusion.unwrap_or(base);
        EntInfo {
            kind: Some(EntKind::Corpse),
            name: String::from_utf8_lossy(&crate::pod::cstr(&c.spawn.spawn.name)).into_owned(),
            pos: c.position,
            corpse: true,
            player_corpse: c.player.is_some(),
            character_id: c.player.as_ref().map_or(0, |p| p.character_id),
            coin: [
                c.loot.coin.copper,
                c.loot.coin.silver,
                c.loot.coin.gold,
                c.loot.coin.platinum,
            ],
            npc_type_id: c.loot.npc_type_id,
            level: i32::from(c.loot.level),
            race,
            base_race: base.0,
            class: sp.class_,
            gender,
            base_gender: base.1,
            bodytype: 1, // BodyType::Humanoid
            size: sp.size,
            // `Mob::Mob` keeps a u8 of the deity
            deity: u32::from({ sp.deity } as u8),
            texture: c.loot.texture,
            helmtexture: c.loot.helmtexture,
            ..Default::default()
        }
    }

    /// One entity into a snapshot.
    pub(crate) fn snap_add(&self, snap: &mut Snapshot, id: u32) {
        if id > u32::from(u16::MAX) {
            return;
        }
        let id16 = id as u16;
        if let Some(n) = self.entity.npcs.get(&id16) {
            snap.insert(id, self.npc_info(n));
        } else if let Some(c) = self.entity.clients.get(&id16) {
            snap.insert(id, self.client_info(c));
        } else if let Some(c) = self.entity.corpses.get(&id16) {
            snap.insert(id, self.corpse_info(c));
        }
    }

    /// The doors the scripts of the next event can look at (`EntityList:FindDoor`)
    pub(crate) fn snap_doors(&self) {
        let Some(q) = self.quests.as_ref() else {
            return;
        };
        if let Some(t) = self
            .zone
            .as_ref()
            .and_then(|z| z.zone_time.get_current_eq_time_of_day(crate::unix_now()))
        {
            q.clock.store(
                (u32::from(t.hour) << 8) | u32::from(t.minute),
                std::sync::atomic::Ordering::Relaxed,
            );
        }
        let mut g = q.doors.lock().unwrap_or_else(|e| e.into_inner());
        g.clear();
        for d in self.entity.doors.values() {
            let r = &d.row;
            g.entry(u32::from(d.door_id))
                .or_insert_with(|| eq_quest_lua::DoorInfo {
                    entity_id: u32::from(d.entity_id),
                    door_id: u32::from(d.door_id),
                    db_id: r.id as u32,
                    name: r.name.clone(),
                    open_type: r.opentype as u32,
                    lockpick: r.lockpick as u32,
                    key_item: r.keyitem as u32,
                    trigger_door: r.triggerdoor as u32,
                    trigger_type: r.triggertype as u32,
                    pos: [r.pos_x, r.pos_y, r.pos_z, r.heading],
                    size: u32::from(r.size),
                    incline: r.incline as u32,
                    open: d.open,
                    invert_state: r.invert_state as u32,
                    disable_timer: r.disable_timer == 1,
                    dz_switch_id: r.dz_switch_id,
                    no_keyring: r.nokeyring,
                    ldon: r.is_ldon_door != 0,
                    client_version_mask: r.client_version_mask,
                    door_param: r.door_param,
                    guild_id: r.guild as u32,
                    has_dest: d.has_dest,
                    same_dest: d.same_dest,
                    dest_zone: r.dest_zone.clone(),
                    dest_instance: r.dest_instance,
                    dest: [r.dest_x, r.dest_y, r.dest_z, r.dest_heading],
                });
        }
    }

    /// The snapshot an event is sent with, before the entities it names are added (`snap_add`):
    /// empty, with the doors and the clock refreshed. Whatever else a script reads, the script
    /// thread asks for while the zone waits for the event (`snap_all`).
    pub(crate) fn snap_begin(&self) -> Snapshot {
        self.snap_doors();
        Snapshot::new()
    }

    /// Every NPC, client and corpse as scripts see them: what the script thread fetches when a
    /// script looks beyond the entities its event named (an entity list call, another mob's id).
    pub(crate) fn snap_all(&self) -> Snapshot {
        #[cfg(test)]
        crate::quest::WHOLE_ZONE_SNAPSHOTS.with(|c| c.set(c.get() + 1));
        let mut snap = Snapshot::new();
        for n in self.entity.npcs.values() {
            snap.insert(u32::from(n.id), self.npc_info(n));
        }
        for (&id, c) in &self.entity.clients {
            snap.insert(u32::from(id), self.client_info(c));
        }
        for (&id, c) in &self.entity.corpses {
            snap.insert(u32::from(id), self.corpse_info(c));
        }
        let known = self.entity.reserved_info.lock().ok();
        for (id, npc_type) in self.entity.pending_npcs() {
            let info = known.as_ref().and_then(|k| k.get(&id).cloned());
            snap.insert(
                u32::from(id),
                info.unwrap_or_else(|| pending_npc_info(npc_type)),
            );
        }
        snap
    }

    /// Does what a script asked for beyond chat and items.
    /// An action of a script that runs now (`quest::ThreadHost::push`): done, and the entities it touched as the script
    /// sees them afterwards. None: not done, the action waits for `quest_flush` (it would raise a quest event, which
    /// cannot be sent while the script runs).
    pub(crate) fn quest_apply_now(
        &mut self,
        a: super::quest::Action,
        touched: &[u32],
    ) -> Option<Snapshot> {
        // an NPC still being made: what is done to it, or with it, waits behind its spawn
        let other = match &a {
            super::quest::Action::Do(HostAction::MobOp { op, .. }) => mob_op_names(op),
            _ => None,
        };
        let pending = self.entity.pending_npcs();
        if pending
            .iter()
            .any(|&(id, _)| touched.contains(&u32::from(id)) || other == Some(u32::from(id)))
        {
            return None;
        }
        match a {
            super::quest::Action::Do(h) => {
                if !self.quest_now_ok(&h) {
                    return None;
                }
                self.quest_do_sync(h);
            }
            a => self.quest_apply(vec![a]),
        }
        let mut snap = Snapshot::new();
        for &id in touched {
            self.snap_add(&mut snap, id);
        }
        Some(snap)
    }

    /// Runs `f` with the stat changes a script has queued applied, then puts the NPCs back: the script reads what it set,
    /// and the changes themselves happen when their turn in the queue comes.
    pub(crate) fn with_stats<T>(
        &mut self,
        stats: &[(u16, String, String)],
        f: impl FnOnce(&mut Server) -> T,
    ) -> T {
        let mut saved = vec![];
        for (id, stat, value) in stats {
            if let Some(n) = self.entity.npcs.get_mut(id) {
                saved.push((*id, n.stat_state()));
                n.modify_stat(stat, value);
            }
        }
        let r = f(self);
        // newest first: an NPC changed twice ends with what it had before the first
        for (id, state) in saved.into_iter().rev() {
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.restore_stat_state(state);
            }
        }
        r
    }

    /// Can this action be done synchronously, now? (`Action::runs_now` says it may be)
    fn quest_now_ok(&self, h: &HostAction) -> bool {
        match h {
            // NPC::SetHP -> `npc_hp_events`: EVENT_HP when a threshold was armed
            HostAction::SetHp { id, .. } => self
                .entity
                .npcs
                .get(&(*id as u16))
                .is_none_or(|n| n.next_hp_event <= 0 && n.next_inc_hp_event <= 0),
            // a client's level change saves, sends and raises events
            HostAction::SetLevel { id, .. } => self.entity.npcs.contains_key(&(*id as u16)),
            _ => true,
        }
    }

    /// `quest_do` for the actions `Action::runs_now` accepts.
    fn quest_do_sync(&mut self, a: HostAction) {
        match a {
            HostAction::MobOp { id, op } => match op {
                eq_quest_lua::MobOp::Set { key, args } => self.quest_mob_set(id as u16, key, args),
                op => self.quest_mob_op(id as u16, op),
            },
            HostAction::SetHp { id, hp } => self.quest_set_hp(id as u16, hp),
            HostAction::SetLevel { id, level } => self.npc_set_level(id as u16, level),
            HostAction::Teleport { id, pos } => self.quest_teleport(id as u16, pos),
            _ => {}
        }
    }

    /// `Mob::SetHP`.
    fn quest_set_hp(&mut self, id: u16, hp: i64) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.current_hp = hp.min(n.max_hp);
            self.npc_hp_events(id);
        } else if let Some(c) = self.entity.clients.get_mut(&id) {
            c.set_hp(hp);
            let health = c.send_hp_update(true);
            self.send_health_to_targeters(id, health);
        }
    }

    /// `Mob::GMMove`.
    fn quest_teleport(&mut self, id: u16, pos: [f32; 4]) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.position = pos;
            // Mob::GMMove (save_guard_spot defaults to true): the NPC stays there
            n.save_guard_spot(pos);
            let p = crate::zone_npcs::npc_position_update(n);
            self.entity
                .queue_clients(None, false, OP_ClientUpdate, pod::bytes(&p));
        } else if self.entity.clients.contains_key(&id) {
            // the client and those who see it get its place; no zone request, and its pet stays
            self.gm_move_client(id, pos);
        }
    }

    pub(crate) async fn quest_do(&mut self, a: HostAction) {
        if let Some(held) = &mut self.held_for_tick
            && waits_for_tick(&a)
        {
            held.push(a);
            return;
        }
        // heap(): every arm's future is built outside this frame and quest_do_inner's, which a death during a
        // script action stacks up (a debug build sizes a poll frame by the sum of its arms)
        heap(|| self.quest_do_inner(a)).await
    }

    async fn quest_do_inner(&mut self, a: HostAction) {
        match a {
            HostAction::SignalNpcType {
                npc_type,
                signal,
                wait_ms,
            } => {
                // QuestManager::signalwith: a SignalTimer, checked by QuestManager::Process
                let at = std::time::Instant::now()
                    + std::time::Duration::from_millis(u64::from(wait_ms));
                self.signal_timers.push((at, npc_type, signal));
            }
            // NPC::CheckSignal: EVENT_SIGNAL goes out at once, not queued for the next signal check
            HostAction::SignalNpc { npc, signal } => {
                self.quest_event_npc(Event::Signal, npc as u16, None, &signal.to_string(), 0, &[]);
            }
            HostAction::Depop { id, start_timer } => {
                self.npc_depop(id as u16, start_timer).await;
            }
            HostAction::DepopType {
                npc_type,
                start_timer,
                all,
            } => {
                let mut ids: Vec<u16> = self
                    .entity
                    .npcs
                    .values()
                    .filter(|n| n.npc_type.npc_id == npc_type)
                    .map(|n| n.id)
                    .collect();
                ids.sort_unstable();
                if !all {
                    ids.truncate(1);
                }
                for id in ids {
                    self.npc_depop(id, start_timer).await;
                }
            }
            HostAction::Spawn {
                npc_type,
                pos,
                unique,
                grid,
                id,
            } => {
                let reserved = id.map(|i| i as u16);
                // a reserved id was already checked against the NPCs there when the script ran
                if reserved.is_none()
                    && unique
                    && self
                        .entity
                        .npcs
                        .values()
                        .any(|n| n.npc_type.npc_id == npc_type)
                {
                    return;
                }
                let Some(nid) = heap(|| self.quest_spawn_npc_as(npc_type, pos, reserved)).await
                else {
                    // not made: the script's NPC never appears
                    if let Some(r) = reserved {
                        self.entity.abandon_reserved(r);
                        self.quest_failed_spawns.push(r);
                    }
                    return;
                };
                if unique
                    && let Some(made) = self
                        .zone
                        .as_mut()
                        .and_then(|z| z.spawns.boot_unique.as_mut())
                {
                    made.push(npc_type);
                }
                if grid != 0 {
                    self.quest_mob_op(nid, eq_quest_lua::MobOp::AssignWaypoints(grid));
                }
            }
            HostAction::DiscordSend { webhook, message } => {
                self.send_discord_message(&webhook, &message);
            }
            HostAction::SpawnFromSpawn2 { spawn2_id } => {
                heap(|| self.quest_spawn_from_spawn2(spawn2_id)).await;
            }
            HostAction::SetTime {
                hour,
                minute,
                update_world,
            } => self.zone_set_time(hour, minute, update_world),
            HostAction::UpdateSpawnTimer { spawn2_id, ms } => {
                self.quest_update_spawn_timer(spawn2_id, ms).await;
            }
            HostAction::DepopZone { start_timer } => self.zone_depop(start_timer).await,
            HostAction::RepopZone { forced } => heap(|| self.zone_repop(forced)).await,
            HostAction::Guild {
                client,
                create,
                guild_id,
                rank,
                name,
                leader,
            } => {
                if create {
                    self.quest_create_guild(client as u16, &name, &leader).await;
                } else {
                    heap(|| self.quest_set_guild(client as u16, guild_id, rank)).await;
                }
            }
            HostAction::DzLockoutOp {
                character,
                kind,
                expedition,
                event,
                seconds,
                uuid,
            } => {
                self.quest_dz_lockout_op(character, kind, &expedition, &event, seconds, &uuid)
                    .await
            }
            HostAction::ExpModifierSet {
                character,
                zone,
                version,
                value,
                aa,
                scope,
            } => {
                self.set_exp_modifier(character, zone, version, value, aa, scope)
                    .await
            }
            HostAction::ZoneSet { key, value } => match key {
                "hotzone" => {
                    if let Some(z) = self.zone.as_mut() {
                        z.is_hotzone = value != 0;
                    }
                }
                "instance_timer" => self.set_instance_timer(value.max(0) as u32),
                // QuestManager::processmobswhilezoneempty: Zone::quest_idle_override
                "process_mobs_while_zone_empty" => {
                    if let Some(z) = self.zone.as_mut() {
                        z.spawns.quest_idle_override = value != 0;
                    }
                }
                "instance_time_remaining" => {
                    if let Some(z) = self.zone.as_mut() {
                        z.instance_time_remaining = value as u32;
                    }
                }
                "signal" => {
                    if let Some(z) = self.zone.as_mut() {
                        z.zone_signals.push_back(value as i32);
                    }
                }
                // eq.clear_opcode(op) / eq.map_opcodes(): ClearMappedOpcode / MapOpcodes (every handler back)
                "clear_opcode" => {
                    if let Ok(op) = u16::try_from(value) {
                        self.cleared_opcodes.insert(eq_rof2::EmuOp(op));
                    }
                }
                "map_opcodes" => self.cleared_opcodes.clear(),
                // eq.remove_spawn_point(spawn2_id)
                "remove_spawn_point" => self.remove_spawn_point(value as u32).await,
                // eq.end_dz_task([send_fail]): TaskManager::EndCurrentDzTask, ServerOP_SharedTaskEndByDz
                // (ServerSharedTaskEnd_Struct { character_id, task_id, dz_id, send_fail }) for this zone's dz
                "end_dz_task" => {
                    if self.rules.b("TaskSystem:EnableTaskSystem")
                        && let Some(dz_id) = self.dz_here().map(|d| d.id)
                    {
                        let mut b = vec![0u8; 16];
                        b[8..12].copy_from_slice(&dz_id.to_le_bytes());
                        b[12] = u8::from(value != 0);
                        self.world.send(0x0318, &b);
                    }
                }
                // eq.clear_npctype_cache(id): Zone::ClearNPCTypeCache, every type for an id <= 0
                "clear_npctype_cache" => {
                    if let Some(z) = self.zone.as_mut() {
                        if value <= 0 {
                            z.spawns.npctable.clear();
                        } else {
                            z.spawns.npctable.remove(&(value as u32));
                        }
                    }
                }
                // eq.reloadzonestaticdata: QuestManager::ReloadZoneStaticData
                "reload_static_data" => {
                    if self.zone.is_some() {
                        heap(|| self.reload_static_data()).await;
                    }
                }
                // Zone::DisableRespawnTimers: every spawn point waits for ever
                "disable_respawn_timers" => {
                    if let Some(z) = self.zone.as_mut() {
                        for s in &mut z.spawns.spawn2_list {
                            s.respawn_time = u32::MAX;
                        }
                    }
                }
                // Zone::ClearSpawnTimers: the saved respawn rows of this instance
                "clear_spawn_timers" => {
                    let ids: Vec<u32> = self
                        .zone
                        .as_ref()
                        .map(|z| z.spawns.spawn2_list.iter().map(|s| s.spawn2_id).collect())
                        .unwrap_or_default();
                    for id in ids {
                        self.update_respawn_time(id, 0).await;
                    }
                }
                // QuestManager::rain / snow / setsky (QueueClients(.., ignore_sender = false): every client)
                "rain" | "snow" | "sky" => {
                    let w = value as u32;
                    if key == "sky" {
                        if let Some(z) = self.zone.as_mut() {
                            z.newzone_data.sky = w as u8;
                            let p = crate::pod::to_vec(&z.newzone_data);
                            self.entity
                                .queue_clients(None, false, eq_rof2::ops::OP_NewZone, &p);
                        }
                    } else {
                        let snow = key == "snow";
                        if let Some(z) = self.zone.as_mut() {
                            z.zone_weather = if snow {
                                (w as u8).wrapping_add(1)
                            } else {
                                w as u8
                            };
                        }
                        let mut p = [0u8; 8];
                        p[0] = u8::from(snow);
                        p[4..8].copy_from_slice(&w.to_le_bytes());
                        self.entity
                            .queue_clients(None, false, eq_rof2::ops::OP_Weather, &p);
                    }
                }
                _ => {}
            },
            HostAction::ToggleSpawnEvent {
                event_id,
                enabled,
                strict,
                reset_base,
            } => {
                self.toggle_spawn_event(event_id, enabled, strict, reset_base)
                    .await;
            }
            HostAction::SpawnCondition {
                zone,
                instance,
                condition,
                value,
            } => {
                let (short, inst) = self.here();
                let Some(z) = self.zone.as_mut() else { return };
                let fx = z.spawns.conditions.set_condition(
                    (&short, inst),
                    &zone,
                    instance,
                    condition,
                    value,
                    false,
                );
                self.apply_cond_effects(fx).await;
            }
            HostAction::QuestSay {
                npc,
                client,
                text,
                speak_mode,
                journal_mode,
                language,
                msg_type,
            } => {
                // Mob::QuestJournalledSay: EntityList::QuestJournalledSayClose to the clients within 200 (or the
                // dialogue windows of those that target the NPC); the initiator is the target spawn
                if self.rules.b("Chat:QuestDialogueUsesDialogueWindow") {
                    self.say_in_dialogue_windows(npc as u16, &text);
                    return;
                }
                let name = self.mob_clean_name(npc as u16);
                let mut b = vec![speak_mode as u8, journal_mode as u8, language as u8];
                b.extend(msg_type.to_le_bytes());
                b.extend(client.to_le_bytes());
                b.extend(name.as_bytes());
                b.push(0);
                b.extend([0u8; 12]);
                b.extend(eq_db_repos::latin1_encode(&text));
                b.push(0);
                self.entity.queue_close_clients(
                    npc as u16,
                    false,
                    200.0,
                    eq_rof2::ops::OP_SpecialMesg,
                    &b,
                );
            }
            HostAction::Illusion { id, args } => {
                let id = id as u16;
                let cur = self
                    .entity
                    .npcs
                    .get(&id)
                    .map(|n| (n.race, n.gender, n.size))
                    .or_else(|| {
                        self.entity
                            .clients
                            .get(&id)
                            .map(|c| (c.race, c.gender, c.size))
                    });
                let Some((race, gender, size)) = cur else {
                    return;
                };
                let max = u8::MAX;
                self.send_illusion(
                    id,
                    &crate::illusion::Appearance {
                        gender_id: args.gender.unwrap_or(gender),
                        race_id: args.race.unwrap_or(race),
                        size: args.size.unwrap_or(size),
                        texture: args.texture.unwrap_or(max),
                        helmet_texture: args.helmtexture.unwrap_or(max),
                        hair: args.hairstyle.unwrap_or(max),
                        hair_color: args.haircolor.unwrap_or(max),
                        beard: args.beard.unwrap_or(max),
                        beard_color: args.beardcolor.unwrap_or(max),
                        eye_color_one: args.eyecolor1.unwrap_or(max),
                        eye_color_two: args.eyecolor2.unwrap_or(max),
                        face: args.luclinface.unwrap_or(max),
                        drakkin_details: args.drakkin_details.unwrap_or(u32::MAX),
                        drakkin_heritage: args.drakkin_heritage.unwrap_or(u32::MAX),
                        drakkin_tattoo: args.drakkin_tattoo.unwrap_or(u32::MAX),
                        target: None,
                    },
                );
            }
            HostAction::SpawnOp { spawn2_id, op } => {
                use eq_quest_lua::SpawnOp;
                let Some(z) = self.zone.as_mut() else { return };
                let Some(idx) = z
                    .spawns
                    .spawn2_list
                    .iter()
                    .position(|s| s.spawn2_id == spawn2_id)
                else {
                    return;
                };
                match op {
                    SpawnOp::Repop(delay) => z.spawns.spawn2_list[idx].repop(delay),
                    SpawnOp::Depop => z.spawns.spawn2_list[idx].depop(),
                    SpawnOp::Reset => {
                        let sp = &mut z.spawns;
                        sp.spawn2_list[idx].reset(sp.random.as_mut());
                    }
                    SpawnOp::Enable(on) => z.spawns.spawn2_list[idx].enabled = on,
                    SpawnOp::SetNpcPointer(npc) => {
                        z.spawns.spawn2_list[idx].npc = u16::try_from(npc).ok().filter(|&n| n != 0);
                    }
                    SpawnOp::SetVariance(v) => z.spawns.spawn2_list[idx].variance = v,
                    SpawnOp::SetRespawnTimer(v) => z.spawns.spawn2_list[idx].respawn_time = v,
                    SpawnOp::SetCurrentNpcId(v) => z.spawns.spawn2_list[idx].current_npc_id = v,
                    SpawnOp::ForceDespawn => self.spawn2_force_despawn(idx).await,
                    SpawnOp::LoadGrid => self.spawn2_load_grid(idx, 0),
                }
            }
            HostAction::SendSound { client } => {
                // Client::SendSound: the fixed 68 bytes of the C++ (memset truncates its values)
                let mut x = vec![0u8; 68];
                x[0] = 0x22;
                x[4..6].fill(0x02);
                x[8..10].fill(0x24);
                x[12..14].fill(0x01);
                x[16] = 0x05;
                for o in [40, 44, 48, 52, 56, 60, 64] {
                    x[o..o + 4].fill(0xFF);
                }
                if let Some(c) = self.entity.clients.get_mut(&(client as u16)) {
                    c.queue(eq_rof2::ops::OP_Sound, x);
                }
            }
            HostAction::SpellFinished {
                caster,
                target,
                spell,
                resist_adjust,
                is_proc,
                slot,
                mana_used,
            } => {
                if let Some(entry) = u16::try_from(spell)
                    .ok()
                    .and_then(|s| self.spells.get(s).cloned())
                {
                    // `Mob::SpellFinished(.., resist_adjust, isproc)` of a script: the adjust given (0 by default)
                    // is what the spell lands with, not the spell's resist difficulty
                    self.script_resist_adjust = Some(resist_adjust);
                    self.spell_finished_false = false;
                    crate::client_packet::heap(|| {
                        self.spell_finished_ex(caster as u16, target as u16, &entry, is_proc)
                    })
                    .await;
                    self.script_resist_adjust = None;
                    if !self.spell_finished_false {
                        self.script_spell_costs(caster as u16, &entry, slot, mana_used, is_proc)
                            .await;
                    }
                }
            }
            HostAction::DeleteItem {
                client,
                slot,
                quantity,
                update_client,
            } => {
                self.delete_item_in_inventory(
                    client as u16,
                    slot as i16,
                    quantity as i16,
                    update_client,
                    true,
                )
                .await;
            }
            HostAction::Spawn2Enabled { spawn2_id, enabled } => {
                self.quest_spawn2_status(spawn2_id, enabled).await;
            }
            HostAction::SignalClient { client, signal } => {
                self.quest_event_player(Event::Signal, client as u16, &signal.to_string());
            }
            // Mob::CameraEffect: OP_CameraEffect to one client or to everyone
            HostAction::CameraEffect {
                client,
                duration,
                intensity,
            } => {
                let mut b = duration.to_le_bytes().to_vec();
                b.extend(intensity.to_le_bytes());
                match client {
                    Some(c) => {
                        if let Some(c) = self.entity.clients.get_mut(&(c as u16)) {
                            c.queue_connected(eq_rof2::ops::OP_CameraEffect, b);
                        }
                    }
                    None => {
                        self.entity
                            .queue_clients(None, false, eq_rof2::ops::OP_CameraEffect, &b)
                    }
                }
            }
            HostAction::ZoneFlag { client, zone, set } => {
                let id = client as u16;
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return;
                };
                let cid = c.character_id;
                let sql = if set && c.zone_flags.insert(zone) {
                    Some(format!(
                        "INSERT INTO {} (charID, zoneID) VALUES ({cid}, {zone})",
                        self.db.t("zone_flags")
                    ))
                } else if !set && c.zone_flags.remove(&zone) {
                    Some(format!(
                        "DELETE FROM {} WHERE charID = {cid} AND zoneID = {zone}",
                        self.db.t("zone_flags")
                    ))
                } else {
                    None
                };
                if let Some(sql) = sql {
                    self.queue_sql(cid, sql).await;
                }
            }
            HostAction::AddAaPoints { client, points } => {
                let id = client as u16;
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return;
                };
                // Client::AddAAPoints: the points, EVENT_AA_GAIN, the gain message
                c.pp.aapoints = c.pp.aapoints.wrapping_add(points);
                let total = c.pp.aapoints;
                c.pending_events
                    .push((crate::quest::Event::AaGain, points.to_string()));
                let (p, t) = (points.to_string(), total.to_string());
                if points == 1 && total == 1 {
                    c.message_string_args(15, 8019, &[t.as_bytes()]);
                } else if points == 1 && total > 1 {
                    c.message_string_args(15, 8020, &[t.as_bytes()]);
                } else {
                    c.message_string_args(15, 8021, &[p.as_bytes(), t.as_bytes()]);
                }
                self.send_aa_stats(id);
                self.flush_client_events(id);
            }
            HostAction::NpcAddItem {
                npc,
                item_id,
                charges,
                equip,
                augments,
            } => {
                self.load_items(std::iter::once(item_id).chain(augments).collect())
                    .await;
                if let Some(item) = self.get_item(item_id)
                    && let Some(n) = self.entity.npcs.get_mut(&(npc as u16))
                {
                    crate::loot::npc_add_item(n, &item, charges, equip, augments);
                    // NPC::AddLootDrop: EVENT_LOOT_ADDED
                    self.quest_event_loot_added(npc as u16, item_id, charges, augments);
                    self.npc_update_light(npc as u16);
                }
            }
            HostAction::NpcAddLootTable { npc, table } => {
                // AddLootTable(loottable_id, is_global = false): the table's coin replaces the NPC's
                let npc = npc as u16;
                if let Some(mut n) = self.entity.npcs.remove(&npc) {
                    let id = table.unwrap_or(n.npc_type.loottable_id);
                    self.roll_loot_table(&mut n, id, false).await;
                    self.entity.npcs.insert(npc, n);
                }
            }
            HostAction::NpcRemoveItem {
                npc,
                item_id,
                quantity,
                slot,
            } => {
                if let Some(n) = self.entity.npcs.get_mut(&(npc as u16)) {
                    crate::loot::npc_remove_item(n, item_id, quantity, slot);
                }
                self.npc_update_light(npc as u16);
            }
            HostAction::NpcClearLoot { npc } => {
                if let Some(n) = self.entity.npcs.get_mut(&(npc as u16)) {
                    n.loot_items.clear();
                }
                self.npc_update_light(npc as u16);
            }
            HostAction::NpcLootCash {
                npc,
                copper,
                silver,
                gold,
                platinum,
            } => {
                if let Some(n) = self.entity.npcs.get_mut(&(npc as u16)) {
                    n.loot_coin = crate::loot::Coin {
                        copper,
                        silver,
                        gold,
                        platinum,
                    };
                }
            }
            HostAction::AddItem {
                client,
                item_id,
                charges,
                augments,
                attuned,
                slot,
            } => {
                // a script's numbers are not trusted: no oversize stacks, and the item only
                // goes to a free equipment/general slot (else the cursor)
                self.load_items(vec![item_id]).await;
                let cap = self.get_item(item_id).map_or(0, |i| {
                    i32::from(if i.Stackable != 0 {
                        i.StackSize.max(1)
                    } else {
                        i.MaxCharges
                    })
                });
                let charges = i32::from(charges).min(cap.max(1)) as i16;
                use crate::inventory_profile::invslot;
                let cursor = invslot::slotCursor;
                let free = i16::try_from(slot).ok().filter(|&s| {
                    (invslot::EQUIPMENT_BEGIN..=invslot::GENERAL_END).contains(&s)
                        && self.entity.clients.get(&(client as u16)).is_some_and(|c| {
                            c.items.inv.slot_enabled(s) && c.items.inv.get(s).is_none()
                        })
                });
                self.summon_item(
                    client as u16,
                    item_id,
                    charges,
                    augments,
                    attuned,
                    free.unwrap_or(cursor) as u16,
                    (0, 0, 0),
                )
                .await;
            }
            HostAction::MobOp { id, op } => match op {
                // `Client:CampAllBots`: `Bot::BotOrderCampAll` camps (and depops) the owner's bots at once
                eq_quest_lua::MobOp::BotCampAll { class_id } => {
                    self.bot_order_camp_all(id as u16, class_id).await;
                }
                // `Bot:AddBotItem` and `Bot:RemoveBotItem`: the item rows are written
                eq_quest_lua::MobOp::BotAddItem {
                    slot,
                    item_id,
                    charges,
                    attuned,
                    augments,
                } => {
                    self.load_items(
                        std::iter::once(item_id)
                            .chain(augments)
                            .filter(|&i| i != 0)
                            .collect(),
                    )
                    .await;
                    self.bot_add_item(id as u16, slot as i16, item_id, charges, attuned, augments)
                        .await;
                }
                eq_quest_lua::MobOp::BotTimer {
                    op,
                    kind,
                    id: item,
                    value,
                } => {
                    if kind == 2 && item != 0 {
                        self.load_items(vec![item]).await;
                    }
                    self.bot_timer_op(
                        id as u16,
                        op,
                        crate::bot::lua_ops::TimerKind::from_code(kind),
                        item,
                        value,
                    );
                }
                eq_quest_lua::MobOp::BotApplySpell {
                    spell,
                    duration,
                    level,
                    kind,
                    allow_pets,
                    raid_group_only,
                    set_duration,
                } => {
                    use crate::bot::apply_spell::ApplySpellType;
                    let t = match kind {
                        0 => ApplySpellType::Solo,
                        1 => ApplySpellType::Group,
                        _ => ApplySpellType::Raid,
                    };
                    if set_duration {
                        self.bot_set_spell_duration(
                            id as u16,
                            spell,
                            duration,
                            level,
                            t,
                            allow_pets,
                            raid_group_only,
                        )
                        .await;
                    } else {
                        self.bot_apply_spell(
                            id as u16,
                            spell,
                            duration,
                            t,
                            allow_pets,
                            raid_group_only,
                        )
                        .await;
                    }
                }
                eq_quest_lua::MobOp::BotReload { what } => match what {
                    // Bot::DeleteBot (no camp: the bot stays in the zone)
                    0 => {
                        heap(|| self.bot_delete_bot(id as u16)).await;
                    }
                    1 => {
                        heap(|| self.bot_load_spell_lists(id as u16)).await;
                    }
                    _ => heap(|| self.bot_load_spell_settings_only(id as u16)).await,
                },
                eq_quest_lua::MobOp::BotRemoveItem(item_id) => {
                    self.bot_remove_item(id as u16, item_id).await;
                }
                eq_quest_lua::MobOp::AddDzLockout {
                    expedition,
                    event,
                    seconds,
                    uuid,
                } => {
                    // Client::AddDzLockout(.., update_db): the character row, then the timers
                    let Some(cid) = self
                        .entity
                        .clients
                        .get(&(id as u16))
                        .map(|c| c.character_id)
                    else {
                        return;
                    };
                    let l = crate::dz_db::DzLockout::create(
                        &expedition,
                        &event,
                        seconds,
                        &uuid,
                        self.rules.r("Expedition:LockoutDurationMultiplier"),
                        crate::unix_now(),
                    );
                    self.db.dz_add_character_lockout(&[cid], &l).await;
                    self.dz_send_lockout_timers(id as u16).await;
                }
                // `Mob::Kill`: `Death(this, 0, SPELL_UNKNOWN, SkillHandtoHand)`
                eq_quest_lua::MobOp::Kill => {
                    let id = id as u16;
                    let hit = eq_formulas::combat::DamageHitInfo {
                        skill: eq_formulas::mob::skill::HAND_TO_HAND,
                        ..Default::default()
                    };
                    // Client::Death: not before `ClientFinishedLoading`
                    // shortcut: what a script queued for the client after this still names the id its corpse takes (as
                    // after a `Damage` that kills); remap the queue if a script needs it
                    match self.entity.clients.get(&id).map(|c| c.conn_state) {
                        Some(crate::client::ConnState::ClientConnectFinished) => {
                            heap(|| self.client_melee_death(id, id, &hit, None, None)).await;
                        }
                        Some(_) => {}
                        None => heap(|| self.npc_death(id, id, &hit, None, None)).await,
                    }
                }
                eq_quest_lua::MobOp::Damage {
                    from,
                    damage,
                    spell_id,
                    skill,
                    avoidable,
                    buffslot,
                    buff_tic,
                } => {
                    // `Mob::Damage(.., avoidable, buffslot, iBuffTic)`: the flags reach CommonDamage
                    self.damage_opts = Some((avoidable, buffslot));
                    heap(|| {
                        self.quest_damage_dot(
                            from as u16,
                            id as u16,
                            damage,
                            spell_id,
                            skill,
                            buff_tic,
                        )
                    })
                    .await;
                    self.damage_opts = None;
                }
                eq_quest_lua::MobOp::AddExpCon {
                    exp,
                    conlevel,
                    resexp,
                } => {
                    self.client_add_exp_rez(
                        id as u16,
                        exp,
                        conlevel,
                        crate::death::EXP_SOURCE_QUEST,
                        resexp,
                    )
                    .await;
                }
                eq_quest_lua::MobOp::DamageArea {
                    damage,
                    distance,
                    filter,
                    percent,
                } => {
                    heap(|| self.quest_damage_area(id as u16, damage, distance, filter, percent))
                        .await;
                }
                eq_quest_lua::MobOp::MeleeSkillAttack {
                    target,
                    weapon_damage,
                    skill,
                    chance_mod,
                    focus,
                    can_riposte,
                } => {
                    heap(|| {
                        self.do_melee_skill_attack_dmg(
                            id as u16,
                            target as u16,
                            i64::from(weapon_damage),
                            usize::try_from(skill).unwrap_or(0),
                            chance_mod,
                            i64::from(focus),
                            can_riposte,
                        )
                    })
                    .await;
                }
                eq_quest_lua::MobOp::Set { key, args } => {
                    heap(|| self.quest_mob_set_async(id as u16, key, args)).await;
                }
                eq_quest_lua::MobOp::ClientSave => {
                    self.client_save(id as u16, 1).await;
                }
                eq_quest_lua::MobOp::NukeItem { item_id, wh } => {
                    self.nuke_item(id as u16, item_id, wh).await;
                }
                eq_quest_lua::MobOp::AltCurrencyAdd { currency, amount } => {
                    self.add_alt_currency(id as u16, currency, amount).await;
                }
                eq_quest_lua::MobOp::AltCurrencySet { currency, value } => {
                    self.set_alt_currency(id as u16, currency, value).await;
                }
                eq_quest_lua::MobOp::SetGmStatus(status) => {
                    self.quest_set_gm_status(id as u16, status).await;
                }
                eq_quest_lua::MobOp::UpdateAdmin(from_db) => {
                    self.quest_update_admin(id as u16, from_db).await;
                }
                eq_quest_lua::MobOp::QuestReadBook { text, ty } => {
                    self.quest_send_book(id as u16, ty, text);
                }
                eq_quest_lua::MobOp::ReadBookByName { name, ty } => {
                    self.quest_read_book_by_name(id as u16, &name, ty).await;
                }
                eq_quest_lua::MobOp::ResetTrade => self.quest_reset_trade(id as u16).await,
                eq_quest_lua::MobOp::SetBindPoint2 {
                    to_zone,
                    to_instance,
                    loc,
                } => {
                    let xyz = [loc[0], loc[1], loc[2]];
                    self.set_bind_point_to(id as u16, to_zone, to_instance, xyz, Some(loc[3]))
                        .await;
                }
                eq_quest_lua::MobOp::SetExp {
                    exp,
                    aa_exp,
                    resexp,
                } => {
                    let source = crate::death::EXP_SOURCE_QUEST;
                    heap(|| self.client_set_exp_and_aa(id as u16, source, exp, aa_exp, resexp))
                        .await;
                }
                eq_quest_lua::MobOp::UseAugmentContainer(slot) => {
                    // Object::HandleAugmentation(this, {container_slot, augment_slot -1}, no world object)
                    heap(|| self.handle_augmentation(id as u16, slot, -1, false)).await;
                }
                eq_quest_lua::MobOp::ShowZoneShardMenu => {
                    self.show_zone_shard_menu(id as u16).await;
                }
                eq_quest_lua::MobOp::ProjectileAnimation {
                    to,
                    item_id,
                    is_arrow,
                    speed,
                    angle,
                    tilt,
                    arc,
                } => {
                    heap(|| {
                        self.projectile_animation_aimed(
                            id as u16, to as u16, item_id, is_arrow, speed, angle, tilt, arc, None,
                        )
                    })
                    .await;
                }
                eq_quest_lua::MobOp::RangedAttackDmg {
                    target,
                    throwing,
                    range_id,
                    ammo_id,
                    weapon_damage,
                    chance_mod,
                    focus,
                } => {
                    let shot = crate::special_attacks::ScriptShot {
                        throwing,
                        range_id,
                        ammo_id,
                        weapon_damage: i64::from(weapon_damage),
                        chance_mod,
                        focus: i64::from(focus),
                        disable_procs: false,
                    };
                    self.quest_ranged_attack_dmg(id as u16, target as u16, shot)
                        .await;
                }
                eq_quest_lua::MobOp::GmCommand {
                    message,
                    ignore_status,
                } => {
                    let m = eq_db_repos::latin1_encode(&message);
                    self.quest_gm_command(id as u16, m, ignore_status).await;
                }
                eq_quest_lua::MobOp::ResetAaRank(aa_id) => {
                    if let Some(data) = self.zone.as_ref().map(|z| z.aa.clone()) {
                        self.reset_aa_rank(id as u16, &data, aa_id).await;
                    }
                }
                eq_quest_lua::MobOp::SpellEffect {
                    caster,
                    spell,
                    partial,
                } => {
                    self.quest_spell_effect(id as u16, caster as u16, spell, partial)
                        .await
                }
                op => self.quest_mob_op(id as u16, op),
            },
            HostAction::Act { id, op } => heap(|| self.quest_act(id as u16, op)).await,
            HostAction::DoorOp {
                door_id,
                op: eq_quest_lua::DoorOp::CreateDatabaseEntry,
            } => {
                let eid = self
                    .entity
                    .doors
                    .iter()
                    .find(|(_, d)| u32::from(d.door_id) == door_id)
                    .map(|(&eid, _)| eid);
                if let Some(eid) = eid {
                    self.door_save(eid).await;
                }
            }
            HostAction::DoorOp { door_id, op } => self.quest_door_op(door_id, op),
            HostAction::CorpseOp {
                id,
                op: eq_quest_lua::CorpseOp::Bury,
            } => {
                self.depop_player_corpse_cmd(id as u16, true).await;
            }
            HostAction::CorpseOp {
                id,
                op:
                    eq_quest_lua::CorpseOp::Summon {
                        client,
                        spell,
                        check_distance,
                    },
            } => {
                if spell {
                    self.summon_corpse_by_spell(client as u16, id as u16).await;
                } else {
                    self.summon_corpse(client as u16, id as u16, check_distance)
                        .await;
                }
            }
            HostAction::CorpseOp { id, op } => self.quest_corpse_op(id as u16, op),
            HostAction::ObjectOp { id, op } => self.quest_object_op(id as u16, op).await,
            HostAction::MerchantSetItem {
                npc_type_id,
                item_id,
                quantity,
            } => {
                // QuestManager::MerchantSetItem: a merchant (class 41) and a real item
                let m = self
                    .entity
                    .npcs
                    .values()
                    .find(|n| n.npc_type.npc_id == npc_type_id && n.class_ == 41)
                    .map(|n| n.npc_type.merchanttype);
                self.load_items(vec![item_id]).await;
                if let Some(merchant_id) = m
                    && self.get_item(item_id).is_some()
                {
                    if !self.merchants.temporary.contains_key(&npc_type_id) {
                        self.load_new_temp_merchant_data(npc_type_id).await;
                    }
                    self.save_temp_item(merchant_id, npc_type_id, item_id, quantity, false)
                        .await;
                }
            }
            HostAction::SendPath { client, target } => {
                self.send_path(client as u16, target.and_then(|t| u16::try_from(t).ok()));
            }
            HostAction::GrantPetNameChange { client } => {
                self.grant_pet_name_change(client as u16).await;
            }
            HostAction::SetPvp { client, on } => {
                // Client::SetPVP(on, message = true): the flag, the message, the appearance, a save
                let id = client as u16;
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.pp.pvp = u8::from(on);
                    if on {
                        c.message_string(262, 552); // Chat::Shout, PVP_ON
                    } else {
                        c.message(262, "You now follow the ways of Order.");
                    }
                    self.send_appearance(id, 4, u32::from(on), true);
                    self.client_save_character_data(id).await;
                }
            }
            HostAction::AddLevelBasedExp {
                client,
                percent,
                max_level,
                ignore_mods,
            } => {
                heap(|| {
                    self.client_add_level_based_exp(
                        client as u16,
                        percent,
                        max_level,
                        ignore_mods,
                        crate::death::EXP_SOURCE_QUEST,
                    )
                })
                .await;
            }
            HostAction::TaskActivity {
                client,
                task_id,
                activity_id,
                count,
            } => {
                // ClientTaskState::UpdateTaskActivity's sanity checks: the client has the task, the
                // activity exists and is not hidden
                let ok = self.entity.clients.get(&(client as u16)).is_some_and(|c| {
                    c.tasks.get_task(task_id).is_some_and(|t| {
                        self.tasks
                            .get_task(task_id)
                            .is_some_and(|d| (activity_id as usize) < d.activities.len())
                            && t.activity.get(activity_id as usize).is_some_and(|a| {
                                a.activity_state != crate::tasks::ActivityState::Hidden
                            })
                    })
                });
                if ok {
                    heap(|| {
                        self.update_task_activity(
                            client as u16,
                            task_id,
                            activity_id as usize,
                            count,
                        )
                    })
                    .await;
                }
            }
            HostAction::MessageClose {
                sender,
                skip_sender,
                dist,
                ty,
                msg,
            } => self.quest_message_close(sender as u16, skip_sender, dist, ty, &msg),
            HostAction::Popup {
                client,
                title,
                text,
                popup_id,
                negative_id,
                buttons,
                duration,
                button_names,
                sound_controls,
            } => {
                // Client::SendFullPopup (no button names: "Yes" / "No")
                let (button_one, button_two) =
                    button_names.unwrap_or_else(|| ("Yes".into(), "No".into()));
                let r = crate::dialogue_window::Rendered {
                    title,
                    text,
                    popup_id,
                    negative_id,
                    window_type: buttons,
                    expire_seconds: duration,
                    button_one,
                    button_two,
                    ..Default::default()
                };
                if let Some(mut p) = crate::dialogue_window::popup_packet(&r)
                    && let Some(c) = self.entity.clients.get_mut(&(client as u16))
                {
                    p[4240..4244].copy_from_slice(&sound_controls.to_le_bytes());
                    c.queue(eq_rof2::ops::OP_OnLevelMessage, p);
                }
            }
            HostAction::PopupToClient {
                client,
                title,
                text,
                popup_id,
                buttons,
                duration,
            } => {
                self.send_popup_to_client(client as u16, &title, &text, popup_id, buttons, duration)
            }
            HostAction::Custom { name, id, args } => {
                let hooks = self.hooks.clone();
                hooks.quest_custom_action(self, &name, id, &args).await;
            }
            // Client::QueuePacket(app, ack_req, required_state, filter)
            HostAction::QueuePacket {
                client,
                opcode,
                bypass,
                data,
                required_state,
                filter,
            } => {
                if let Some(c) = self.entity.clients.get_mut(&(client as u16)) {
                    c.queue_from_script(opcode, bypass, data, required_state, filter);
                }
            }
            HostAction::Marquee {
                client,
                typ,
                priority,
                fade_in,
                fade_out,
                duration,
                text,
            } => {
                if let Some(p) =
                    crate::czww::marquee_packet(typ, priority, fade_in, fade_out, duration, &text)
                    && let Some(c) = self.entity.clients.get_mut(&(client as u16))
                {
                    c.queue(eq_rof2::ops::OP_Marquee, p);
                }
            }
            HostAction::SetRule { name, value } => {
                // the script thread reads its own copy of the rules (eq.get_rule)
                if self.rules.set(&name, &value)
                    && let Some(q) = &self.quests
                {
                    q.set_content(self.quest_rules(), self.spells.valid());
                }
            }
            HostAction::SetContentFlag { name, enabled } => {
                self.content
                    .set_content_flag(&self.db, &name, enabled)
                    .await;
                // Zone::ReloadContentFlags: ServerReload::Type::ContentFlags to every zone
                self.send_reload(6, true);
            }
            HostAction::VoiceTell {
                owner,
                to,
                macro_num,
                voice,
            } => {
                // ServerVoiceMacro_Struct { From[64], To[64], Type 1 (tell), Voice, MacroNumber }, as world
                // would hand it to this zone
                let mut d = vec![0u8; 140];
                let from = eq_db_repos::latin1_encode(&self.mob_clean_name(owner as u16));
                let to = eq_db_repos::latin1_encode(&to);
                d[..from.len().min(63)].copy_from_slice(&from[..from.len().min(63)]);
                d[64..64 + to.len().min(63)].copy_from_slice(&to[..to.len().min(63)]);
                d[128..132].copy_from_slice(&1u32.to_le_bytes());
                d[132..136].copy_from_slice(&voice.to_le_bytes());
                d[136..140].copy_from_slice(&macro_num.to_le_bytes());
                self.world_voice_macro(&d);
            }
            HostAction::SummonAllCorpses { char_id, pos } => {
                // Client::SummonAllCorpses of the character's client in this zone (the C++ assumes one)
                let id = self
                    .entity
                    .clients
                    .iter()
                    .find(|(_, c)| char_id != 0 && c.character_id == char_id)
                    .map(|(id, _)| *id);
                if let Some(id) = id {
                    self.summon_all_corpses(id, pos).await;
                }
            }
            HostAction::UpdateZoneHeader { key, value } => {
                if let Some(z) = self.zone.as_mut() {
                    crate::quest_zone_rows::update_zone_header(&mut z.newzone_data, &key, &value);
                    let p = crate::pod::to_vec(&z.newzone_data);
                    self.entity
                        .queue_clients(None, false, eq_rof2::ops::OP_NewZone, &p);
                }
            }
            HostAction::AddSpawnPoint {
                spawn2_id,
                spawngroup_id,
                pos,
                respawn,
                variance,
                timeleft,
                grid,
                path_when_zone_idle,
                condition_id,
                condition_min_value,
                enabled,
                animation,
            } => {
                self.remove_spawn_point(spawn2_id).await;
                if let Some(z) = self.zone.as_mut() {
                    let sp = &mut z.spawns;
                    let p = crate::spawn2::Spawn2::new(
                        spawn2_id,
                        spawngroup_id,
                        pos,
                        respawn,
                        variance,
                        timeleft,
                        grid,
                        path_when_zone_idle,
                        condition_id as u16,
                        condition_min_value as i16,
                        enabled,
                        animation as u8,
                        sp.random.as_mut(),
                    );
                    sp.spawn2_list.push(p);
                }
            }
            HostAction::Rename { client, name } => {
                let id = client as u16;
                let Some(old) = self
                    .entity
                    .clients
                    .get(&id)
                    .map(|c| eq_db_repos::latin1_decode(&c.name))
                else {
                    return;
                };
                let (color, msg) = if heap(|| self.change_first_name(0, id, &name)).await {
                    (
                        crate::inventory::chat_color::WHITE,
                        format!("Successfully renamed to {name}."),
                    )
                } else {
                    (
                        crate::inventory::chat_color::RED,
                        format!("Failed to rename {old} to {name}."),
                    )
                };
                if let Some(c) = self.cl(id) {
                    c.message(color, &msg);
                }
            }
            HostAction::SendChannelMessage {
                from,
                to,
                channel,
                guild_id,
                language,
                language_skill,
                message,
            } => {
                let to = to.map(|t| eq_db_repos::latin1_encode(&t));
                self.send_channel_message(
                    from as u16,
                    to.as_deref(),
                    channel,
                    guild_id,
                    language,
                    language_skill,
                    &eq_db_repos::latin1_encode(&message),
                );
            }
            HostAction::QuestReward {
                client,
                target,
                coin,
                items,
                exp,
                faction,
                reward_faction,
            } => {
                let id = client as u16;
                let t = target as u16;
                // Mob::IsCharmed of an NPC target
                let charmed = self
                    .entity
                    .npcs
                    .get(&t)
                    .and_then(|n| n.pet.as_ref())
                    .is_some_and(|p| p.pet_type == 3);
                let (mut q_faction, mut q_mod) = (reward_faction.0, reward_faction.1);
                if reward_faction.0 != 0 && reward_faction.1 != 0 && !charmed {
                    heap(|| self.reward_faction(id, reward_faction.0 as i32, reward_faction.1))
                        .await;
                }
                // the legacy flag: the NPC's own faction hits, as a quest
                if faction
                    && !charmed
                    && let Some(nf) = self.entity.npcs.get(&t).map(|n| n.npc_type.combat.faction)
                {
                    heap(|| self.set_faction_level(id, nf, true)).await;
                    (q_faction, q_mod) = (self.primary_faction_of(t) as u32, 1);
                }
                if exp > 0 {
                    self.client_add_exp(id, exp).await;
                }
                // QuestReward_Struct: mob_id, target_id, exp_reward, faction, faction_mod, copper, silver, gold,
                // platinum, item_id[8]
                let mut p = Vec::with_capacity(68);
                for v in [target, client, exp, q_faction, q_mod as u32] {
                    p.extend(v.to_le_bytes());
                }
                for v in coin {
                    p.extend(v.to_le_bytes());
                }
                for v in items {
                    p.extend(v.to_le_bytes());
                }
                if let Some(c) = self.cl(id) {
                    c.queue(eq_rof2::ops::OP_Sound, p);
                }
            }
            HostAction::DoAnim { id, anim, speed } => {
                self.do_anim_speed(id as u16, anim as u8, speed as u8);
            }
            HostAction::SummonBaggedItems {
                client,
                bag_id,
                items,
            } => {
                self.summon_bagged_items(client as u16, bag_id, &items)
                    .await;
            }
            HostAction::SendMail {
                to,
                from,
                subject,
                message,
            } => {
                let p = ucs_mail_packet(&to, &from, &subject, &message);
                self.world.send(crate::servertalk::OP_UCS_MAIL_MESSAGE, &p);
            }
            HostAction::DecreaseByID {
                client,
                item_id,
                quantity,
            } => {
                self.decrease_by_id(client as u16, item_id, quantity).await;
            }
            HostAction::PutItemInInventory {
                client,
                slot,
                item_id,
                charges,
                augments,
                attuned,
                data,
            } => {
                // Client::PutItemInInventory(slot, inst): the instance of the item is put in the slot as it is
                let Some(inst) = self
                    .quest_item_instance(item_id, charges, augments, attuned, data)
                    .await
                else {
                    return;
                };
                let id = self.handin_client(client as u16);
                // a destination that takes nothing leaves a handed-in item for the hand-in to give back
                let lands = self
                    .entity
                    .clients
                    .get(&id)
                    .is_some_and(|c| c.items.inv.accepts(slot));
                if !lands && self.handin_holds(&inst) {
                    return;
                }
                let inst = if lands {
                    self.handin_take_pushed(inst)
                } else {
                    Some(inst)
                };
                if let Some(inst) = inst {
                    self.put_item_in_inventory(id, slot, inst, true).await;
                }
            }
            HostAction::PushItemOnCursor {
                client,
                item_id,
                charges,
                augments,
                attuned,
                data,
            } => {
                // a Kill() earlier in the script may have given the client a new id
                let client = self.handin_client(client as u16);
                if let Some(inst) = self
                    .quest_item_instance(item_id, charges, augments, attuned, data)
                    .await
                    && self.entity.clients.contains_key(&client)
                    && let Some(inst) = self.handin_take_pushed(inst)
                {
                    self.push_item_on_cursor(client, inst, true).await;
                }
            }
            HostAction::DropItem { client, slot } => {
                self.drop_item(client as u16, slot, true).await;
            }
            // the raw InventoryProfile calls of `Lua_Inventory`: the in-memory profile only
            HostAction::InvPut {
                client,
                slot,
                item_id,
                charges,
                augments,
                attuned,
                data,
            } => {
                if let Some(inst) = self
                    .quest_item_instance(item_id, charges, augments, attuned, data)
                    .await
                    && let Some(c) = self.cl(client as u16)
                {
                    c.items.inv.put_item(slot, inst);
                }
            }
            HostAction::InvPushCursor {
                client,
                item_id,
                charges,
                augments,
                attuned,
                data,
            } => {
                if let Some(inst) = self
                    .quest_item_instance(item_id, charges, augments, attuned, data)
                    .await
                    && let Some(c) = self.cl(client as u16)
                {
                    c.items.inv.push_cursor(inst);
                }
            }
            HostAction::InvPop { client, slot } => {
                if let Some(c) = self.cl(client as u16) {
                    let _ = c.items.inv.pop_item(slot);
                }
            }
            HostAction::InvSwap {
                client,
                source,
                dest,
            } => {
                if let Some(c) = self.cl(client as u16) {
                    c.items.inv.swap_item(source, dest, 0, 0, 0, 0, 0);
                }
            }
            HostAction::RemoveItem {
                client,
                item_id,
                quantity,
            } => {
                self.remove_item_by_id(client as u16, item_id, quantity)
                    .await;
            }
            HostAction::ParcelDelivery { slot, to } => {
                self.send_parcel_delivery_to_world(slot, &to);
            }
            HostAction::SummonItemIntoInventory {
                client,
                item_id,
                charges,
                augments,
                attuned,
            } => {
                self.summon_item_into_inventory(client as u16, item_id, charges, augments, attuned)
                    .await;
            }
            HostAction::CreateGroundObject {
                item,
                pos,
                decay_ms,
            } => {
                // EntityList::CreateGroundObject: nothing for an unknown item
                self.load_items(vec![item]).await;
                if let Some(data) = self.get_item(item) {
                    let charges = data.MaxCharges;
                    let inst = crate::item_instance::ItemInstance::create_base(
                        data,
                        charges,
                        &mut self.items.serials,
                    );
                    let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
                    let o = crate::doors::Object::for_item(inst, pos, decay_ms, zone_id);
                    self.add_object(o, true);
                }
            }
            HostAction::CreateModelObject {
                entity_id,
                model,
                pos,
                kind,
                decay_ms,
            } => {
                let id = entity_id as u16;
                if id != 0 {
                    self.entity.take_reserved(id);
                    let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
                    let mut o =
                        crate::doors::Object::from_model(&model, pos, kind, decay_ms, zone_id);
                    crate::doors::fix_object_z(
                        self.zone.as_ref().and_then(|z| z.spawns.map.as_ref()),
                        &mut o,
                    );
                    self.add_object_with_id(o, id, true);
                }
            }
            HostAction::CreateNpc { spec, pos } => {
                heap(|| self.quest_create_npc(&spec, pos)).await;
            }
            HostAction::CreateDoor {
                entity_id,
                model,
                pos,
                open_type,
                size,
            } => {
                let id = entity_id as u16;
                if id != 0 {
                    self.create_door(&model, pos, open_type, size, Some(id))
                        .await;
                }
            }
            HostAction::ZoneEmote { color, msg } => {
                for c in self.entity.clients.values_mut() {
                    c.message(color, &msg);
                }
            }
            // Mob::SetNextHPEvent / Mob::SetNextIncHPEvent (inc)
            HostAction::SetNextHpEvent { npc, percent, inc } => {
                if let Some(n) = self.entity.npcs.get_mut(&(npc as u16)) {
                    if inc {
                        n.next_inc_hp_event = percent;
                    } else {
                        n.next_hp_event = percent;
                    }
                }
            }
            HostAction::SetHp { id, hp } => self.quest_set_hp(id as u16, hp),
            HostAction::GrantAa {
                id,
                aa_id,
                points,
                ignore_cost,
            } => {
                self.grant_aa(id as u16, aa_id, points, ignore_cost).await;
            }
            HostAction::GrantAllAa {
                id,
                unlock_level,
                skip_grant_only,
            } => {
                self.grant_all_aa_points(id as u16, unlock_level, skip_grant_only)
                    .await;
            }
            HostAction::SetLevel { id, level } => {
                let id = id as u16;
                if self.entity.npcs.contains_key(&id) {
                    self.npc_set_level(id, level);
                } else if self.entity.clients.contains_key(&id) {
                    heap(|| self.client_set_level(id, level)).await;
                }
            }
            HostAction::Teleport { id, pos } => self.quest_teleport(id as u16, pos),
            HostAction::MovePc {
                client,
                zone_id,
                pos,
            } => {
                self.move_pc(client as u16, zone_id, 0, pos);
            }
            HostAction::DzCreated { dz_id } => {
                self.dz_announce_created(dz_id).await;
            }
            HostAction::DzMessages {
                character_id,
                messages,
            } => {
                self.dz_tell_character(character_id, &messages).await;
            }
            HostAction::DzOp { dz_id, op } => self.dz_apply_op(dz_id, op).await,
            HostAction::MovePcDynamicZone {
                client,
                zone,
                version,
                msg_if_invalid,
            } => {
                self.quest_move_pc_dynamic_zone(client as u16, &zone, version, msg_if_invalid);
            }
            HostAction::CreateTaskDynamicZone {
                client,
                task_id,
                zone,
                version,
                compass,
                safe_return,
                zone_in,
                switch_id,
            } => self.quest_create_task_dz(
                client as u16,
                task_id,
                &zone,
                version,
                [compass, safe_return, zone_in],
                switch_id,
            ),
            HostAction::InstanceUpdateTime {
                instance_id,
                seconds,
            } => self.send_instance_update_time(instance_id, seconds),
            HostAction::MovePcInstance {
                client,
                zone_id,
                instance_id,
                pos,
            } => {
                self.move_pc(client as u16, zone_id, instance_id, pos);
            }
            HostAction::CorpseDelete { corpse } => {
                // Corpse::Delete: the rows of a player corpse go (and its db id), then the depop
                self.delete_player_corpse(corpse as u16).await;
            }
            HostAction::DepopBuriedCorpse { char_id, corpse_id } => {
                self.quest_depop_buried_corpse(char_id, corpse_id).await;
            }
            HostAction::SummonBuriedCorpse { char_id, pos } => {
                self.quest_summon_buried_corpse(char_id, pos).await;
            }
            HostAction::LdonPoints {
                client,
                theme,
                points,
            } => {
                self.update_ldon_points(client as u16, theme, points);
            }
            HostAction::LdonWinLoss {
                client,
                theme,
                win,
                remove,
            } => {
                self.update_ldon_win_loss(client as u16, theme, win, remove)
                    .await;
            }
            HostAction::SetSkill {
                client,
                skill,
                value,
            } => {
                self.set_skill(client as u16, skill as usize, value).await;
            }
            HostAction::AddMoneyToPP {
                client,
                copper,
                silver,
                gold,
                platinum,
                update_client,
            } => {
                let coin = Coin {
                    copper,
                    silver,
                    gold,
                    platinum,
                };
                self.add_money_to_pp_update(client as u16, coin, update_client)
                    .await;
            }
            HostAction::CashReward {
                client,
                copper,
                silver,
                gold,
                platinum,
            } => {
                // Client::CashReward: the coin, then the OP_CashReward window
                let coin = Coin {
                    copper,
                    silver,
                    gold,
                    platinum,
                };
                self.add_money_to_pp_update(client as u16, coin, false)
                    .await;
                if let Some(c) = self.cl(client as u16) {
                    let b: Vec<u8> = [copper, silver, gold, platinum]
                        .iter()
                        .flat_map(|v| v.to_le_bytes())
                        .collect();
                    c.queue(eq_rof2::ops::OP_CashReward, b);
                }
            }
            HostAction::TakeMoneyFromPP {
                client,
                copper,
                update_client,
            } => {
                let Some(c) = self.cl(client as u16) else {
                    return;
                };
                if c.take_money_from_pp(copper, update_client) {
                    // SaveCurrency (RecalcWeight: RoF2 coin has no weight)
                    let (cid, loaded, pp) = (c.character_id, c.currency_loaded, c.pp.clone());
                    if loaded {
                        crate::writer::save_currency(&self.writer, cid, &pp).await;
                    }
                }
            }
            HostAction::GiveCash {
                client,
                copper,
                silver,
                gold,
                platinum,
            } => {
                // QuestManager::givecash (questmgr.cpp:1420): nothing at all for no coin
                if copper > 0 || silver > 0 || gold > 0 || platinum > 0 {
                    self.add_money_to_pp(
                        client as u16,
                        Coin {
                            copper,
                            silver,
                            gold,
                            platinum,
                        },
                    )
                    .await;
                }
            }
            HostAction::ReturnHandin {
                npc,
                client,
                items,
                copper,
                silver,
                gold,
                platinum,
            } => {
                self.handin_return(
                    npc as u16,
                    client as u16,
                    items,
                    Coin {
                        copper,
                        silver,
                        gold,
                        platinum,
                    },
                )
                .await;
            }
            HostAction::ListOp(op) => self.quest_list_op(op).await,
            HostAction::Payload {
                kind,
                id,
                payload_id,
                value,
            } => {
                // EVENT_PAYLOAD with "payload_id payload_value"
                let data = format!("{payload_id} {value}");
                match kind {
                    0 => {
                        self.quest_event_npc(
                            crate::quest::Event::Payload,
                            id as u16,
                            None,
                            &data,
                            0,
                            &[],
                        );
                    }
                    1 => {
                        self.quest_event_player(crate::quest::Event::Payload, id as u16, &data);
                    }
                    _ => {
                        self.quest_event_zone(
                            crate::quest::Event::Payload,
                            &data,
                            0,
                            Default::default(),
                        );
                    }
                }
            }
            HostAction::ClientOp { id, op } => {
                self.quest_client_op(id as u16, op).await;
            }
            HostAction::ItemSet {
                client,
                slot,
                bag,
                key,
                num,
                text,
            } => {
                self.quest_item_set(client as u16, slot, bag, key, num, &text)
                    .await;
            }
            HostAction::InvDelete {
                client,
                slot,
                quantity,
            } => {
                self.quest_inv_delete(client as u16, slot, quantity).await;
            }
            HostAction::GroupOp(op) => match op {
                eq_quest_lua::GroupOp::Disband(gid) => self.disband_group(gid, true).await,
                eq_quest_lua::GroupOp::Message {
                    sender,
                    language,
                    msg,
                } => {
                    self.send_group_chat(sender as u16, language, 100, msg.as_bytes())
                        .await;
                }
                eq_quest_lua::GroupOp::SplitMoney { splitter, coin } => {
                    self.quest_group_split_money(splitter as u16, coin).await;
                }
                eq_quest_lua::GroupOp::RaidSplitMoney { rid, group, coin } => {
                    self.quest_raid_split_money(rid, group, coin).await;
                }
                eq_quest_lua::GroupOp::SplitExp { raid, id, exp, mob } => {
                    heap(|| self.quest_split_exp(raid, id, exp, mob as u16)).await;
                }
                eq_quest_lua::GroupOp::SetLeader { gid, mob } => {
                    self.quest_group_set_leader(gid, mob as u16);
                }
                eq_quest_lua::GroupOp::CastGroupSpell {
                    raid,
                    id,
                    caster,
                    spell,
                    group,
                } => {
                    self.quest_cast_group_spell(raid, id, caster as u16, spell, group)
                        .await;
                }
            },
            HostAction::MultiQuestItems { npc, items } => {
                if let Some(n) = self.entity.npcs.get_mut(&(npc as u16)) {
                    n.multiquest_items = (!items.is_empty()).then(|| items.into());
                }
            }
            // `NPC:AddToHateList(other, hate, damage, yell)` is `Mob::AddToHateList(other, hate, damage, yell, false, false)`: the whole add
            // (attack.cpp:3054-3290: AddRampage and the refusals, the hate modifier, the initial bonus, ImprovedTaunt, the damage credit,
            // the owner of a pet or merc, the pets of the NPC told)
            // shortcut: frenzy and buff_tic (Lua args 5 and 6) are not read; read them when a script passes them.
            HostAction::AddToHateList {
                npc,
                target,
                hate,
                damage,
                yell,
            } => {
                self.add_to_hate_list_ex(target as u16, npc as u16, hate, damage, false, yell);
            }
            HostAction::RemoveFromHateList { npc, target } => {
                self.npc_remove_from_hate_list(npc as u16, target as u16);
            }
            // Mob::WipeHateList
            HostAction::WipeHateList { npc } => {
                if let Some(n) = self.entity.npcs.get_mut(&(npc as u16)) {
                    let ids: Vec<u16> = n.combat.hate.ids().collect();
                    for i in ids {
                        n.combat.hate.remove(i);
                    }
                    n.combat.target = None;
                }
            }
            HostAction::Attack { npc, target } => {
                if let Some(n) = self.entity.npcs.get_mut(&(npc as u16)) {
                    n.combat.hate.add(target as u16, 1, 0);
                }
            }
            HostAction::SetProximity { npc, min, max, say } => {
                if self.entity.npcs.contains_key(&(npc as u16)) {
                    self.quest_prox
                        .npcs
                        .insert(npc as u16, crate::quest_prox::Prox { min, max, say });
                    if say {
                        self.quest_prox.say_in_use = true;
                    }
                }
            }
            HostAction::ClearProximity { npc } => {
                self.quest_prox.npcs.remove(&(npc as u16));
            }
            HostAction::ProximitySay { enable } => self.quest_prox.say_in_use = enable,
            HostAction::SetAnim { npc_type, anim } => self.quest_set_anim(npc_type, anim),
            HostAction::SetRunning { id, running } => {
                if let Some(n) = self.entity.npcs.get_mut(&(id as u16)) {
                    n.is_running = running;
                }
            }
            HostAction::ModifyNpcStat { id, stat, value } => {
                // NPC::ModifyNPCStat: the entity variable, then the stat itself
                if let Some(n) = self.entity.npcs.get_mut(&(id as u16)) {
                    n.modify_stat(&stat, &value);
                }
                self.store_modified_stats(id as u16);
            }
            HostAction::CrossZone(m) => self.send_cz_ww(&m),
            // Mob::SendSpellEffect: to one client, the zone, or the close clients
            HostAction::SendSpellEffect {
                id,
                effect,
                duration,
                finish_delay,
                zone_wide,
                unk020,
                perm_effect,
                client,
            } => self.send_spell_effect(
                id as u16,
                effect,
                duration,
                finish_delay,
                zone_wide,
                unk020,
                perm_effect,
                client as u16,
            ),
            HostAction::NotifyNewTitles { client } => {
                if let Some(c) = self.cl(client as u16) {
                    c.queue(eq_rof2::ops::OP_NewTitlesAvailable, vec![]);
                }
            }
            HostAction::SetAppearance {
                id,
                value,
                ignore_self,
            } => self.quest_set_appearance(id as u16, value, ignore_self),
            HostAction::RewardFaction {
                client,
                faction,
                amount,
            } => {
                heap(|| self.reward_faction(client as u16, faction, amount)).await;
            }
            HostAction::NpcFactionHits {
                client,
                npc_faction,
            } => {
                heap(|| self.set_faction_level(client as u16, npc_faction, false)).await;
            }
            HostAction::Faction {
                client,
                faction,
                value,
                temp,
            } => {
                heap(|| self.set_faction_level2(client as u16, faction, value, temp)).await;
            }
            HostAction::BeginCast {
                id,
                spell,
                cast_time,
            } => {
                let begin = eq_rof2::structs::emu::BeginCast_Struct {
                    caster_id: id as u16,
                    spell_id: spell as u16,
                    cast_time,
                };
                self.entity.queue_close_clients(
                    id as u16,
                    false,
                    self.rules.i("Range:BeginCast") as f32,
                    eq_rof2::ops::OP_BeginCast,
                    eq_rof2::pod::bytes(&begin),
                );
            }
            HostAction::TypesTemporaryPets {
                owner,
                npc_type,
                target,
                name,
                duration,
                follow,
                stick,
            } => {
                let name = (!name.is_empty()).then(|| name.into_bytes());
                let target = (target != 0).then_some(target as u16);
                heap(|| {
                    self.types_temporary_pets(
                        owner as u16,
                        npc_type,
                        target,
                        name,
                        duration,
                        follow,
                        stick,
                    )
                })
                .await;
            }
            HostAction::CastSpell {
                caster,
                target,
                spell,
                cast_time,
            } => {
                self.quest_cast_spell(caster as u16, target as u16, spell, cast_time)
                    .await;
            }
        }
    }

    /// NPC::CheckHPEvents (Mob::SendHPUpdate's EVENT_HP): the percentage dropped below, or rose above,
    /// the one a script asked for.
    pub(crate) fn npc_hp_events(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let ratio = if n.max_hp > 0 {
            (n.current_hp.max(0) * 100 / n.max_hp) as i32
        } else {
            0
        };
        let mut fire = vec![];
        if n.next_hp_event > 0 && ratio < n.next_hp_event {
            fire.push((n.next_hp_event, 0));
            n.next_hp_event = -1;
        }
        if n.next_inc_hp_event > 0 && ratio > n.next_inc_hp_event {
            fire.push((n.next_inc_hp_event, 1));
            n.next_inc_hp_event = -1;
        }
        for (pct, inc) in fire {
            self.quest_event_npc(Event::Hp, id, None, &pct.to_string(), inc, &[]);
        }
    }

    /// QuestManager::spawn2 for an NPC type: the NPC type row, an NPC at the place, its loot.
    pub(crate) async fn quest_spawn_npc(&mut self, npc_type: u32, pos: [f32; 4]) -> Option<u16> {
        self.quest_spawn_npc_as(npc_type, pos, None).await
    }

    /// QuestManager::spawn2's NPC (the type loaded, loot, spells), under a reserved id when given.
    pub(crate) async fn quest_spawn_npc_as(
        &mut self,
        npc_type: u32,
        pos: [f32; 4],
        reserved: Option<u16>,
    ) -> Option<u16> {
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let z = self.zone.as_mut()?;
        let mut table = std::mem::take(&mut z.spawns.npctable);
        let t = self
            .db
            .load_npc_types_data(&mut table, npc_type, None, disable_last)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable = table;
        }
        let Some(t) = t else {
            log!(Quests, "eq.spawn2: NPC type {npc_type} was not found");
            return None;
        };
        let (t, level_roll) = self.npc_roll_level(Arc::clone(&t));
        let mut npc = Npc::new(t, 0, pos, level_roll);
        npc.save_guard_spot(npc.position);
        self.npc_add_loot_table(&mut npc).await;
        self.npc_add_spells(&mut npc).await;
        Some(self.add_npc_as(npc, reserved))
    }
}

impl Server {
    /// The instance a script hands back: the engine's own copy with what the script set on it, else one
    /// made from the item, charges, augments and attuned flag. None for an unknown item.
    async fn quest_item_instance(
        &mut self,
        item_id: u32,
        charges: i32,
        augments: [u32; 6],
        attuned: bool,
        data: Option<Box<eq_quest_lua::ItemExt>>,
    ) -> Option<crate::item_instance::ItemInstance> {
        if let Some(x) = &data
            && let Some(whole) = &x.instance.0
            && let Some(whole) = whole.downcast_ref::<crate::item_instance::ItemInstance>()
        {
            let mut inst = whole.clone();
            inst.charges = charges as i16;
            inst.attuned = attuned;
            inst.color = x.color;
            inst.price = x.price;
            inst.custom_data = x.custom_data.iter().cloned().collect();
            inst.evolving.current_amount = x.evolve_amount;
            inst.evolving.progression = f64::from_bits(x.evolve_progression);
            return Some(inst);
        }
        self.load_items(std::iter::once(item_id).chain(augments).collect())
            .await;
        let item = self.get_item(item_id)?;
        let mut inst = crate::item_instance::ItemInstance::create_base(
            item,
            charges as i16,
            &mut self.items.serials,
        );
        for (i, a) in augments.iter().enumerate().filter(|(_, a)| **a != 0) {
            if let Some(ad) = self.get_item(*a) {
                let aug =
                    crate::item_instance::ItemInstance::create_base(ad, 0, &mut self.items.serials);
                inst.put_augment(i as u8, aug);
            }
        }
        inst.attuned = attuned;
        // what the script set on an item it made itself (ItemInst(id)); unset stays the item's own
        if let Some(x) = data {
            if x.color != 0 {
                inst.color = x.color;
            }
            if x.price != 0 {
                inst.price = x.price;
            }
            inst.custom_data.extend(x.custom_data);
            if x.evolve_amount != 0 {
                inst.evolving.current_amount = x.evolve_amount;
            }
            if x.evolve_progression != 0 {
                inst.evolving.progression = f64::from_bits(x.evolve_progression);
            }
        }
        Some(inst)
    }
}

/// `QuestManager::SendMail`: ServerMailMessageHeader_Struct {from[64], to[64], subject[128], message[]} (the message
/// ends with its terminator).
pub(crate) fn ucs_mail_packet(to: &str, from: &str, subject: &str, message: &str) -> Vec<u8> {
    let mut p = vec![0u8; 256];
    for (at, len, s) in [(0, 64, from), (64, 64, to), (128, 128, subject)] {
        let b = eq_db_repos::latin1_encode(s);
        let n = b.len().min(len - 1);
        p[at..at + n].copy_from_slice(&b[..n]);
    }
    p.extend(eq_db_repos::latin1_encode(message));
    p.push(0);
    p
}

#[cfg(test)]
mod mutator_tests {
    use super::*;
    use crate::item_instance::{ItemInstance, Serials};
    use eq_quest_lua::HostAction;
    use std::sync::Arc;

    #[test]
    fn the_mail_packet_has_from_to_subject_and_the_message() {
        let p = ucs_mail_packet("Bob", "Alice", "Hi", "Body text");
        assert_eq!(p.len(), 256 + "Body text".len() + 1);
        assert_eq!(&p[..6], b"Alice\0");
        assert_eq!(&p[64..68], b"Bob\0");
        assert_eq!(&p[128..131], b"Hi\0");
        assert_eq!(&p[256..], b"Body text\0");
        // a field that is too long is cut to leave its terminator
        let long = "x".repeat(100);
        let p = ucs_mail_packet(&long, "A", "S", "m");
        assert_eq!(p[64 + 62], b'x');
        assert_eq!(p[64 + 63], 0);
    }

    fn stack(s: &mut crate::Server, client: u16, slot: i16, id: u32, charges: i16) {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.Stackable = 1;
        d.StackSize = 20;
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(
                slot,
                ItemInstance::new(Arc::new(d), charges, &mut Serials::default()),
            );
    }

    fn held(s: &crate::Server, client: u16, slot: i16) -> Option<i32> {
        s.entity.clients[&client]
            .items
            .inv
            .get(slot)
            .map(|i| i32::from(i.charges))
    }

    /// `Mob:IsFeared()` is true for the fear of a spell, not only for the flee at low HP (`Mob::IsFeared`).
    #[tokio::test]
    async fn a_mob_feared_by_a_spell_is_feared_to_a_script() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let feared = |s: &crate::Server| {
            [
                s.npc_info(&s.entity.npcs[&npc]).state,
                s.client_info(&s.entity.clients[&client]).state,
            ]
            .map(|b| b & eq_quest_lua::STATE_FEARED != 0)
        };
        assert_eq!(feared(&s), [false, false]);
        s.entity.npcs.get_mut(&npc).unwrap().buffs.feared = true;
        s.entity.clients.get_mut(&client).unwrap().buffs.feared = true;
        assert_eq!(feared(&s), [true, true]);
    }

    /// `Client::DecreaseByID`: false when the possessions and bags hold too few (nothing is taken); otherwise the
    /// stack gives the quantity; the bank is not looked in.
    #[tokio::test]
    async fn decrease_by_id_takes_from_the_possessions_and_refuses_when_short() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        stack(&mut s, client, 23, 7001, 5);
        // the bank (slot 2000) is not counted
        stack(&mut s, client, 2000, 7001, 9);
        assert!(
            !s.decrease_by_id(client, 7001, 6).await,
            "5 in the bags, the bank does not count"
        );
        assert_eq!(held(&s, client, 23), Some(5), "nothing was taken");
        assert!(s.decrease_by_id(client, 7001, 3).await);
        assert_eq!(held(&s, client, 23), Some(2));
        assert_eq!(held(&s, client, 2000), Some(9), "the bank is left alone");
        assert!(!s.decrease_by_id(client, 7002, 1).await, "no such item");
    }

    /// The raw `Inventory` calls act on the in-memory profile only: a put, a swap, a cursor push and a pop leave
    /// the database and the client's packets alone (the C++ `InventoryProfile` does the same).
    #[tokio::test]
    async fn the_raw_inventory_calls_change_the_profile_in_memory_only() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        let row = eq_db_repos::tables::items::Items {
            id: 7101,
            Name: "Thing".into(),
            ..Default::default()
        };
        s.items.source.absorb(&[row], &s.rules.clone());
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        let c = u32::from(client);
        let id_at = |s: &crate::Server, slot: i16| {
            s.entity.clients[&client]
                .items
                .inv
                .get(slot)
                .map(|i| i.id())
        };
        s.quest_do(HostAction::InvPut {
            data: None,
            client: c,
            slot: 23,
            item_id: 7101,
            charges: 1,
            augments: [0; 6],
            attuned: false,
        })
        .await;
        assert_eq!(id_at(&s, 23), Some(7101));
        s.quest_do(HostAction::InvSwap {
            client: c,
            source: 23,
            dest: 24,
        })
        .await;
        assert_eq!((id_at(&s, 23), id_at(&s, 24)), (None, Some(7101)));
        s.quest_do(HostAction::InvPushCursor {
            data: None,
            client: c,
            item_id: 7101,
            charges: 1,
            augments: [0; 6],
            attuned: false,
        })
        .await;
        assert_eq!(
            s.entity.clients[&client]
                .items
                .inv
                .cursor_item()
                .map(|i| i.id()),
            Some(7101)
        );
        s.quest_do(HostAction::InvPop {
            client: c,
            slot: 24,
        })
        .await;
        assert_eq!(id_at(&s, 24), None);
        assert!(
            s.entity.clients[&client].outbox.is_empty(),
            "nothing was sent to the client"
        );
        // what the script asks the zone first: PutItem's slot answer, SwapItem's verdict on a copy
        assert_eq!(s.quest_inv_get(client, "PutSlot", [23.0, 0.0]), Some(23.0));
        // (a slot outside every range the profile knows is not refused: the C++ falls through the same way)
        assert_eq!(
            s.quest_inv_get(client, "PutSlot", [9999.0, 0.0]),
            Some(9999.0)
        );
        assert_eq!(s.quest_inv_get(client, "SwapItem", [23.0, 24.0]), Some(1.0));
        assert_eq!(id_at(&s, 24), None, "asking does not swap");
    }

    /// What a script set on an item it made itself (`ItemInst(id)`) stays on the pushed one.
    #[tokio::test(flavor = "current_thread")]
    async fn a_pushed_new_item_keeps_what_the_script_set() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 7301;
        let mut items = crate::item_data::DbItems::default();
        items.insert(d);
        s.items.source = Box::new(items);
        s.quest_do(HostAction::PushItemOnCursor {
            client: u32::from(client),
            item_id: 7301,
            charges: 1,
            augments: [0; 6],
            attuned: false,
            data: Some(Box::new(eq_quest_lua::ItemExt {
                color: 5,
                price: 7,
                custom_data: vec![("k".into(), "v".into())],
                evolve_amount: 9,
                evolve_progression: 0.5f64.to_bits(),
                ..Default::default()
            })),
        })
        .await;
        let got = s.entity.clients[&client].items.inv.cursor.front().unwrap();
        assert_eq!((got.color, got.price), (5, 7));
        assert_eq!(got.custom_data.get("k").map(String::as_str), Some("v"));
        assert_eq!(got.evolving.current_amount, 9);
        assert_eq!(got.evolving.progression, 0.5);
    }

    /// `Object:DeleteItem(index)`: a container object loses the item at that bag index; a plain object is left alone.
    #[tokio::test]
    async fn object_delete_item_takes_one_item_out_of_a_container_object() {
        use eq_quest_lua::ObjectOp;
        let (mut s, _client, _npc) = crate::spell_effects::tests::zone_fixture();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 7201;
        d.ItemClass = crate::item_data::item::ITEM_CLASS_BAG;
        d.BagSlots = 10;
        let mut bag = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        for (idx, id) in [(1u8, 7202u32), (3, 7203)] {
            let mut c: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            c.ID = id;
            bag.contents.insert(
                idx,
                ItemInstance::new(Arc::new(c), 1, &mut Serials::default()),
            );
        }
        let mut data: eq_rof2::structs::emu::Object_Struct = eq_rof2::pod::zeroed();
        data.x = 1.0;
        let mut o = crate::doors::Object::from_struct(0, 2, 3, data);
        o.item = Some(bag);
        let id = s.add_object(o, false);
        s.quest_object_op(id, ObjectOp::DeleteItem(3)).await;
        let held: Vec<u8> = s.entity.objects[&id]
            .item
            .as_ref()
            .unwrap()
            .contents
            .keys()
            .copied()
            .collect();
        assert_eq!(
            held,
            vec![1],
            "the item at index 3 is gone, the other stays"
        );
        // an object without a bag is not touched
        let mut o2 = crate::doors::Object::from_struct(0, 2, 3, data);
        let mut plain: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        plain.ID = 7204;
        o2.item = Some(ItemInstance::new(
            Arc::new(plain),
            1,
            &mut Serials::default(),
        ));
        let id2 = s.add_object(o2, false);
        s.quest_object_op(id2, ObjectOp::DeleteItem(0)).await;
        assert!(s.entity.objects[&id2].item.is_some());
    }

    /// `HostAction::RemoveItem` is `Client::RemoveItem`: the quantity from the stack.
    #[tokio::test]
    async fn remove_item_and_put_item_in_inventory_act_on_the_inventory() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        stack(&mut s, client, 23, 7001, 5);
        s.quest_do(HostAction::RemoveItem {
            client: u32::from(client),
            item_id: 7001,
            quantity: 2,
        })
        .await;
        assert_eq!(held(&s, client, 23), Some(3));
    }
}

#[cfg(test)]
mod weather_tests {
    use eq_quest_lua::HostAction;

    /// QuestManager::ReloadZoneStaticData: Zone::ReloadStaticData, which drops the cached veteran rewards.
    /// Before, eq.reloadzonestaticdata did not exist.
    #[tokio::test]
    async fn reloadzonestaticdata_reloads_the_static_data() {
        // it needs a connection; the static tables it has no copy of just read as failed
        crate::itest::with_scratch(&[("veteran_reward_templates", "1=0")], |db| async move {
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            s.vet_rewards = Some(vec![]);
            s.quest_do(HostAction::ZoneSet {
                key: "reload_static_data",
                value: 0,
            })
            .await;
            assert!(s.vet_rewards.is_none());
        })
        .await;
    }

    /// lua_add_spawn_point / lua_remove_spawn_point: a new point replaces the one with its id (one point,
    /// the new values); remove takes it off. Before, neither function existed.
    #[tokio::test]
    async fn add_and_remove_spawn_point() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let add = |respawn| HostAction::AddSpawnPoint {
            spawn2_id: 900001,
            spawngroup_id: 5,
            pos: [1.0, 2.0, 3.0, 4.0],
            respawn,
            variance: 0,
            timeleft: 0,
            grid: 0,
            path_when_zone_idle: false,
            condition_id: 0,
            condition_min_value: 0,
            enabled: true,
            animation: 0,
        };
        let points = |s: &crate::Server| {
            s.zone
                .as_ref()
                .unwrap()
                .spawns
                .spawn2_list
                .iter()
                .filter(|p| p.spawn2_id == 900001)
                .map(|p| p.respawn_time)
                .collect::<Vec<_>>()
        };
        s.quest_do(add(60)).await;
        s.quest_do(add(90)).await;
        assert_eq!(points(&s), [90]);
        s.quest_do(HostAction::ZoneSet {
            key: "remove_spawn_point",
            value: 900001,
        })
        .await;
        assert!(points(&s).is_empty());
    }

    /// QuestManager::rename: a name Database::CheckNameFilter refuses keeps the client's name and says so in red.
    /// Before, eq.rename did not exist.
    #[tokio::test]
    async fn rename_refused_keeps_the_name() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.name = b"Target".to_vec();
        let a = s.entity.add_client(c);
        s.quest_do(HostAction::Rename {
            client: u32::from(a),
            name: "Ab1".into(),
        })
        .await;
        let c = &s.entity.clients[&a];
        assert_eq!(c.name, b"Target");
        let said: Vec<String> = c
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_SpecialMesg)
            .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
            .collect();
        assert!(
            said.iter()
                .any(|m| m.contains("Failed to rename Target to Ab1.")),
            "{said:?}"
        );
    }

    /// QuestManager::SendChannelMessage: ServerOP_ChannelMessage to world from "ZServer" (no client) with the
    /// channel, guild, language and text. Before, eq.send_channel_message did not exist.
    #[tokio::test]
    async fn send_channel_message_goes_to_world() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        s.quest_do(HostAction::SendChannelMessage {
            from: 0,
            to: Some("Bob".into()),
            channel: 7,
            guild_id: 3,
            language: 0,
            language_skill: 100,
            message: "hello".into(),
        })
        .await;
        let sent: Vec<Vec<u8>> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|f| u16::from_le_bytes([f[9], f[10]]) == crate::servertalk::OP_CHANNEL_MESSAGE)
            .map(|f| f[11..].to_vec())
            .collect();
        assert_eq!(sent.len(), 1);
        let d = &sent[0];
        assert!(d.windows(8).any(|w| w == b"ZServer\0"));
        assert!(d.windows(6).any(|w| w == b"hello\0"));
        assert!(d.windows(4).any(|w| w == b"Bob\0"));
    }

    /// ClearMappedOpcode / MapOpcodes: a cleared opcode has no handler (its packet goes the unhandled way) until
    /// the opcodes are mapped again. Before, eq.clear_opcode and eq.map_opcodes did not exist.
    #[tokio::test]
    async fn clear_opcode_until_map_opcodes() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let a = s.entity.add_client(c);
        let op = eq_rof2::ops::OP_Camp;
        s.unhandled_opcodes.clear();
        s.handle_packet(a, op, &[]).await;
        assert!(s.unhandled_opcodes.is_empty());
        s.quest_do(HostAction::ZoneSet {
            key: "clear_opcode",
            value: i64::from(op.0),
        })
        .await;
        s.unhandled_opcodes.clear();
        s.handle_packet(a, op, &[]).await;
        assert_eq!(s.unhandled_opcodes.get("OP_Camp"), Some(&1));
        s.quest_do(HostAction::ZoneSet {
            key: "map_opcodes",
            value: 0,
        })
        .await;
        s.unhandled_opcodes.clear();
        s.handle_packet(a, op, &[]).await;
        assert!(s.unhandled_opcodes.is_empty());
    }

    /// Client::QuestReward's window: QuestReward_Struct in OP_Sound with the NPC, the client, the experience, the
    /// coin and the items; the legacy faction flag puts the NPC's primary faction in with amount 1. Before, no
    /// reward window was sent and the faction flag did nothing.
    #[tokio::test]
    async fn quest_reward_sends_the_reward_window() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        let a = s.entity.add_client(c);
        let mut t = crate::npc_types::NpcType::default();
        t.combat.faction = -55;
        let n = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(t),
            0,
            [0.0; 4],
            None,
        ));
        s.quest_do(HostAction::QuestReward {
            client: u32::from(a),
            target: u32::from(n),
            coin: [1, 2, 3, 4],
            items: [1001, 0, 0, 0, 0, 0, 0, 0],
            exp: 0,
            faction: true,
            reward_faction: (0, 0),
        })
        .await;
        let p: Vec<Vec<u8>> = s.entity.clients[&a]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_Sound)
            .map(|(_, d)| d.clone())
            .collect();
        assert_eq!(p.len(), 1);
        let u = |i: usize| u32::from_le_bytes(p[0][i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!(p[0].len(), 68);
        assert_eq!((u(0), u(1), u(2)), (u32::from(n), u32::from(a), 0));
        // an npc_faction_id of -55 is its own primary faction
        assert_eq!((u(3) as i32, u(4)), (-55, 1));
        assert_eq!((u(5), u(6), u(7), u(8), u(9)), (1, 2, 3, 4, 1001));
    }

    /// QuestManager::voicetell: OP_VoiceMacroOut from the owner's clean name to the named client, voice and
    /// macro in place. Before, eq.voice_tell did not exist.
    #[tokio::test]
    async fn voice_tell_reaches_the_named_client() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.name = b"Target".to_vec();
        let a = s.entity.add_client(c);
        s.quest_do(HostAction::VoiceTell {
            owner: u32::from(a),
            to: "Target".into(),
            macro_num: 4,
            voice: 7,
        })
        .await;
        let sent: Vec<Vec<u8>> = s.entity.clients[&a]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_VoiceMacroOut)
            .map(|(_, d)| d.clone())
            .collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(&sent[0][..6], b"Target");
        assert_eq!((sent[0][64], sent[0][72], sent[0][76]), (1, 7, 4));
    }

    /// QuestManager::UpdateZoneHeader: the named field (any case; arrays take the value four times) and
    /// the header to every client. Before, eq.update_zone_header did not exist.
    #[tokio::test]
    async fn update_zone_header_sets_the_field_and_resends() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        let a = s.entity.add_client(c);
        let set = |k: &str, v: &str| HostAction::UpdateZoneHeader {
            key: k.into(),
            value: v.into(),
        };
        s.quest_do(set("FOG_RED", "200")).await;
        s.quest_do(set("gravity", "0.25")).await;
        s.quest_do(set("nonsense", "1")).await;
        let n = s.zone.as_ref().unwrap().newzone_data;
        assert_eq!({ n.fog_red }, [200; 4]);
        assert_eq!({ n.gravity }, 0.25);
        let sent = s.entity.clients[&a]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_NewZone)
            .count();
        assert_eq!(sent, 3);
    }

    /// Zone::ClearNPCTypeCache: one cached type by id, all of them for 0. Before, eq.clear_npctype_cache
    /// did not exist.
    #[tokio::test]
    async fn clear_npctype_cache_drops_one_or_all() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = std::sync::Arc::new(crate::npc_types::NpcType::default());
        let table = &mut s.zone.as_mut().unwrap().spawns.npctable;
        table.insert(1, t.clone());
        table.insert(2, t);
        let clear = |value| HostAction::ZoneSet {
            key: "clear_npctype_cache",
            value,
        };
        s.quest_do(clear(1)).await;
        let keys = |s: &crate::Server| {
            let mut k: Vec<u32> = s
                .zone
                .as_ref()
                .unwrap()
                .spawns
                .npctable
                .keys()
                .copied()
                .collect();
            k.sort();
            k
        };
        assert_eq!(keys(&s), [2]);
        s.quest_do(clear(0)).await;
        assert!(keys(&s).is_empty());
    }

    /// RuleManager::SetRule: a known rule takes the value; an unknown one or an empty value changes nothing.
    /// Before, eq.set_rule did not exist.
    #[tokio::test]
    async fn set_rule_changes_the_zone_rule() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let set = |name: &str, value: &str| HostAction::SetRule {
            name: name.into(),
            value: value.into(),
        };
        s.quest_do(set("World:PVPMinLevel", "12")).await;
        assert_eq!(s.rules.i("World:PVPMinLevel"), 12);
        s.quest_do(set("World:PVPMinLevel", "")).await;
        s.quest_do(set("World:NoSuchRule", "3")).await;
        assert_eq!(s.rules.i("World:PVPMinLevel"), 12);
    }

    /// QuestManager::processmobswhilezoneempty: Zone::quest_idle_override on and off.
    /// Before, eq.process_mobs_while_zone_empty did not exist and the override was never set.
    #[tokio::test]
    async fn process_mobs_while_zone_empty_sets_the_idle_override() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let set = |value| HostAction::ZoneSet {
            key: "process_mobs_while_zone_empty",
            value,
        };
        s.quest_do(set(1)).await;
        assert!(s.zone.as_ref().unwrap().spawns.quest_idle_override);
        s.quest_do(set(0)).await;
        assert!(!s.zone.as_ref().unwrap().spawns.quest_idle_override);
    }

    /// QuestManager::rain / snow / setsky: the zone's weather, its sky and the packets to every client
    #[tokio::test]
    async fn rain_snow_and_sky_change_the_zone_and_tell_the_clients() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        let a = s.entity.add_client(c);
        let sent = |s: &mut crate::Server, op| {
            let c = s.entity.clients.get_mut(&a).unwrap();
            let v: Vec<Vec<u8>> = c
                .outbox
                .iter()
                .filter(|(o, _)| *o == op)
                .map(|(_, b)| b.clone())
                .collect();
            c.outbox.clear();
            v
        };
        s.quest_do(HostAction::ZoneSet {
            key: "rain",
            value: 2,
        })
        .await;
        assert_eq!(s.zone.as_ref().unwrap().zone_weather, 2);
        let p = sent(&mut s, eq_rof2::ops::OP_Weather);
        assert_eq!((p[0][0], p[0][4]), (0, 2));
        s.quest_do(HostAction::ZoneSet {
            key: "snow",
            value: 1,
        })
        .await;
        assert_eq!(
            s.zone.as_ref().unwrap().zone_weather,
            2,
            "snow stores weather + 1"
        );
        let p = sent(&mut s, eq_rof2::ops::OP_Weather);
        assert_eq!((p[0][0], p[0][4]), (1, 1));
        s.quest_do(HostAction::ZoneSet {
            key: "sky",
            value: 7,
        })
        .await;
        assert_eq!(s.zone.as_ref().unwrap().newzone_data.sky, 7);
        assert_eq!(sent(&mut s, eq_rof2::ops::OP_NewZone).len(), 1);
    }
}

#[cfg(test)]
mod create_tests {
    use eq_quest_lua::HostAction;

    /// eq.create_door / create_ground_object_from_model: the reserved entity id becomes the door's and the object's
    #[tokio::test]
    async fn a_door_and_a_model_object_take_the_reserved_ids() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let id = match s.entity.reserve_spawn(u32::MAX, false) {
            Some(eq_quest_lua::SpawnSlot::Reserved(id)) => id as u16,
            other => panic!("{other:?}"),
        };
        s.quest_do(HostAction::CreateModelObject {
            entity_id: u32::from(id),
            model: "BOX".into(),
            pos: [1.0, 2.0, 3.0, 4.0],
            kind: 2,
            decay_ms: 0,
        })
        .await;
        let o = &s.entity.objects[&id];
        assert_eq!((o.kind, o.entity_id), (2, id));
        assert_eq!(crate::pod::cstr(&o.data.object_name), b"BOX".to_vec());
        let did = match s.entity.reserve_spawn(u32::MAX, false) {
            Some(eq_quest_lua::SpawnSlot::Reserved(id)) => id as u16,
            other => panic!("{other:?}"),
        };
        assert_ne!(did, id);
        s.quest_do(HostAction::CreateDoor {
            entity_id: u32::from(did),
            model: "DOOR1".into(),
            pos: [1.0, 2.0, 3.0, 4.0],
            open_type: 58,
            size: 100,
        })
        .await;
        let d = &s.entity.doors[&did];
        assert_eq!((d.entity_id, d.row.opentype, d.row.size), (did, 58, 100));
    }

    /// EntityList::CreateDoor reads the zone's doors again: what the script changes after eq.create_door is on
    /// the doors read then. Before, the change was made at once and the queued create_door threw it away.
    #[tokio::test]
    async fn a_door_change_after_create_door_stays() {
        crate::itest::with_scratch(&[("doors", "zone = 'qeynos2'")], |db| async move {
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            s.load_zone_doors().await;
            let (door_id, open_type) = s
                .entity
                .doors
                .values()
                .map(|d| (u32::from(d.door_id), d.row.opentype))
                .next()
                .unwrap();
            let did = match s.entity.reserve_spawn(u32::MAX, false) {
                Some(eq_quest_lua::SpawnSlot::Reserved(id)) => u32::from(id as u16),
                other => panic!("{other:?}"),
            };
            s.quest_apply(vec![
                crate::quest::Action::Do(HostAction::CreateDoor {
                    entity_id: did,
                    model: "DOOR2".into(),
                    pos: [1.0, 2.0, 3.0, 4.0],
                    open_type: 58,
                    size: 100,
                }),
                crate::quest::Action::Do(HostAction::DoorOp {
                    door_id,
                    op: eq_quest_lua::DoorOp::SetOpenType(open_type as u32 + 1),
                }),
            ]);
            s.quest_flush().await;
            let d = s
                .entity
                .doors
                .values()
                .find(|d| u32::from(d.door_id) == door_id)
                .unwrap();
            assert_eq!(d.row.opentype, open_type + 1);
        })
        .await;
    }
}

#[cfg(test)]
mod zone_set_tests {
    use eq_quest_lua::HostAction;

    /// Zones:Signal queues, SetInstanceTimeRemaining stores (the getter reads it), DisableRespawnTimers sets every spawn point to forever
    #[tokio::test]
    async fn zone_signals_instance_time_and_respawn_timers() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        for (key, v) in [
            ("signal", 5),
            ("signal", 9),
            ("instance_time_remaining", 123),
        ] {
            s.quest_do(HostAction::ZoneSet { key, value: v }).await;
        }
        let z = s.zone.as_ref().unwrap();
        assert_eq!(
            z.zone_signals.iter().copied().collect::<Vec<_>>(),
            vec![5, 9]
        );
        assert_eq!(z.instance_time_remaining, 123);
        assert_eq!(
            crate::quest_zone_fields::zone_field(z, None, "GetInstanceTimeRemaining"),
            Some(eq_quest_lua::ItemVal::Int(123))
        );
        s.quest_do(HostAction::ZoneSet {
            key: "disable_respawn_timers",
            value: 0,
        })
        .await;
        s.quest_do(HostAction::ZoneSet {
            key: "clear_spawn_timers",
            value: 0,
        })
        .await;
        assert!(
            s.zone
                .as_ref()
                .unwrap()
                .spawns
                .spawn2_list
                .iter()
                .all(|p| p.respawn_time == u32::MAX)
        );
    }
}

/// The `MobOp::Set` keys `quest_mob_set_async` handles itself (the database, the item cache, tasks, AAs): they wait
/// for `quest_flush`. Every other key is `quest_mob_set`. A test keeps this list equal to the arms of the function.
pub(crate) const MOB_SET_ASYNC: &[&str] = &[
    "MercSuspend",
    "AddEbonCrystals",
    "AddRadiantCrystals",
    "EnableTask",
    "DisableTask",
    "ResetTaskActivity",
    "TaskSetSelector",
    "UncompleteTask",
    "SendWearChange",
    "SetSlotTint",
    "SetExtraHaste",
    "SetPetOrder",
    "SetPetType",
    "AddLDoNLoss",
    "AddLDoNWin",
    "RemoveLDoNLoss",
    "RemoveLDoNWin",
    "SetLDoNPoints",
    "SetAAEXPPercentage",
    "RemoveAAPoints",
    "ClearFeignAggro",
    "OpenDoorsNear",
    "SetAFK",
    "SetFeigned",
    "SetClientMaxLevel",
    "SetConsumption",
    "SetEXPEnabled",
    "SetBindPoint",
    "SetSkillPoints",
    "IncreaseSkill",
    "SetBaseClass",
    "TrainDisc",
    "UseDiscipline",
    "SetPrimaryWeaponOrnamentation",
    "SetSecondaryWeaponOrnamentation",
    "ResetLeadershipAA",
    "RemoveTitle",
    "SendZoneFlagInfo",
    "SendPEQZoneFlagInfo",
    "LoadZoneFlags",
    "SetItemCooldown",
    "ResetItemCooldown",
    "ResetDisciplineTimer",
    "ResetAllDisciplineTimers",
    "ResetCastbarCooldownBySlot",
    "ResetAllCastbarCooldowns",
    "ResetCastbarCooldownBySpellID",
    "LeaveGroup",
    "GoFish",
    "ForageItem",
    "Kick",
    "WorldKick",
    "RemoveEbonCrystals",
    "RemoveRadiantCrystals",
    "SetEbonCrystals",
    "SetRadiantCrystals",
    "AddPlatinum",
    "SetLanguageSkill",
    "IncreaseLanguageSkill",
    "AddSkill",
    "MaxSkills",
    "DyeArmorBySlot",
    "SetTint",
    "Undye",
    "MemSpell",
    "ScribeSpell",
    "UnmemSpell",
    "UnmemSpellBySpellID",
    "UnmemSpellAll",
    "UnscribeSpell",
    "UnscribeSpellBySpellID",
    "UnscribeSpellAll",
    "TrainDiscBySpellID",
    "UntrainDisc",
    "UntrainDiscBySpellID",
    "UntrainDiscAll",
    "LearnDisciplines",
    "ResetAA",
    "RefundAA",
    "SetAAPoints",
    "SetStartZone",
    "CompleteTask",
    "LockSharedTask",
    "EndSharedTask",
    "FailTask",
    "SendToGuildHall",
    "GrantNameChange",
    "ClearNameChange",
    "IncrementAA",
    "ScribeSpells",
    "SetHideMe",
    "RestoreHealth",
    "AddPVPPoints",
    "CollectItemsRemove",
    "GoToSafeCoords",
    "SetTrackingID",
    "RandomizeFeatures",
    "SetAA",
    // sync, but they raise a quest event themselves (EVENT_SKILL_UP, EVENT_SPELL_FADE), which cannot be sent
    // while the script runs: they wait with the rest
    "CheckIncreaseSkill",
    "CheckNumHitsRemaining",
    "BuffFadeNonPersistDeath",
    "CheckSpecializeIncrease",
];

/// Not done between a client's packets. A kick there makes the client linkdead instead of dropping it, and a
/// script that signals itself would run many rounds per packet (C++ gives a signal per AI pass).
fn waits_for_tick(a: &HostAction) -> bool {
    use eq_quest_lua::MobOp as M;
    match a {
        HostAction::SignalNpc { .. } | HostAction::SignalClient { .. } => true,
        HostAction::MobOp { op, .. } => match op {
            M::Disconnect => true,
            M::Set { key, .. } => matches!(*key, "Kick" | "WorldKick"),
            _ => false,
        },
        _ => false,
    }
}

/// Does this queued action work on the client with entity id `who`? Those of a client that left are dropped:
/// a later client may get the id.
pub(crate) fn acts_on(a: &HostAction, who: u32) -> bool {
    use HostAction as H;
    match a {
        H::ClientOp { id, .. }
        | H::MobOp { id, .. }
        | H::Act { id, .. }
        | H::SetHp { id, .. }
        | H::SetLevel { id, .. }
        | H::Teleport { id, .. }
        | H::Illusion { id, .. }
        | H::GrantAa { id, .. }
        | H::GrantAllAa { id, .. } => *id == who,
        H::SpellFinished { caster, target, .. } | H::CastSpell { caster, target, .. } => {
            *caster == who || *target == who
        }
        H::TypesTemporaryPets { owner, .. } => *owner == who,
        H::ItemSet { client, .. }
        | H::InvDelete { client, .. }
        | H::InvPut { client, .. }
        | H::InvPushCursor { client, .. }
        | H::InvPop { client, .. }
        | H::InvSwap { client, .. }
        | H::DecreaseByID { client, .. }
        | H::PutItemInInventory { client, .. }
        | H::PushItemOnCursor { client, .. }
        | H::RemoveItem { client, .. }
        | H::DeleteItem { client, .. }
        | H::DropItem { client, .. }
        | H::AddItem { client, .. }
        | H::SummonBaggedItems { client, .. }
        | H::SummonItemIntoInventory { client, .. }
        | H::AddMoneyToPP { client, .. }
        | H::TakeMoneyFromPP { client, .. }
        | H::GiveCash { client, .. }
        | H::CashReward { client, .. }
        | H::QuestReward { client, .. }
        | H::ReturnHandin { client, .. }
        | H::AddAaPoints { client, .. }
        | H::AddLevelBasedExp { client, .. }
        | H::SetSkill { client, .. }
        | H::LdonPoints { client, .. }
        | H::LdonWinLoss { client, .. }
        | H::MovePc { client, .. }
        | H::MovePcInstance { client, .. }
        | H::MovePcDynamicZone { client, .. }
        | H::CreateTaskDynamicZone { client, .. }
        | H::TaskActivity { client, .. }
        | H::ZoneFlag { client, .. }
        | H::SignalClient { client, .. }
        | H::Guild { client, .. }
        | H::Rename { client, .. }
        | H::SetPvp { client, .. }
        | H::GrantPetNameChange { client, .. }
        | H::RewardFaction { client, .. }
        | H::NpcFactionHits { client, .. }
        | H::Faction { client, .. } => *client == who,
        _ => false,
    }
}

/// The other mob a mob operation names (a `Set`'s number may be an entity id).
fn mob_op_names(op: &eq_quest_lua::MobOp) -> Option<u32> {
    use eq_quest_lua::MobOp as M;
    match *op {
        M::SetTarget(m)
        | M::CopyHateList(m)
        | M::SetFollowId(m)
        | M::SetHate { target: m, .. }
        | M::Follow { target: m, .. }
        | M::HealDamage { caster: m, .. }
        | M::TranslocateConfirm { caster: m, .. }
        | M::CloneAppearance { other: m, .. }
        | M::FilteredMessage { sender: m, .. } => Some(m),
        M::FaceTarget(m) => m,
        M::Set {
            key: "SetPet" | "SetDuelTarget" | "SetHorseId",
            args,
        } => Some(args[0] as u32),
        M::Set {
            key: "CheckIncreaseSkill",
            args,
        } => Some(args[1] as u32),
        _ => None,
    }
}

/// Can the zone do this mob operation synchronously? `quest_do` awaits the others (they save, kill, damage, cast,
/// hit the database); they stay queued for `quest_flush`.
pub(crate) fn mob_op_is_sync(op: &eq_quest_lua::MobOp) -> bool {
    use eq_quest_lua::MobOp as M;
    match op {
        M::Set { key, .. } => !MOB_SET_ASYNC.contains(key),
        // the arms of `quest_do` that are not the `quest_mob_op` fallthrough
        M::BotCampAll { .. }
        | M::BotAddItem { .. }
        | M::BotTimer { .. }
        | M::BotApplySpell { .. }
        | M::BotReload { .. }
        | M::BotRemoveItem(_)
        | M::AddDzLockout { .. }
        | M::Kill
        | M::Damage { .. }
        | M::AddExpCon { .. }
        | M::DamageArea { .. }
        | M::MeleeSkillAttack { .. }
        | M::ClientSave
        | M::NukeItem { .. }
        | M::AltCurrencyAdd { .. }
        | M::AltCurrencySet { .. }
        | M::SetGmStatus(_)
        | M::UpdateAdmin(_)
        | M::QuestReadBook { .. }
        | M::ReadBookByName { .. }
        | M::ResetTrade
        | M::SetBindPoint2 { .. }
        | M::SetExp { .. }
        | M::UseAugmentContainer(_)
        | M::ShowZoneShardMenu
        | M::ProjectileAnimation { .. }
        | M::RangedAttackDmg { .. }
        | M::GmCommand { .. }
        | M::ResetAaRank(_)
        // like `Kick` and `WorldKick` (MOB_SET_ASYNC): the state change is seen by the next Client::Process, not by the
        // packet loop that raised the event, which would make the client linkdead and not drop it
        | M::Disconnect
        | M::SpellEffect { .. } => false,
        // they raise EVENT_SPELL_FADE (and the charm events)
        M::BuffFade(_) | M::BuffFadeBySpell(_) | M::BuffFadeByEffect { .. } | M::BuffFadeAll => {
            false
        }
        _ => true,
    }
}
