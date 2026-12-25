//! `Bot::FillNPCTypeStruct`, `Bot::Bot` (the load constructor), `BotDatabase::LoadBot`, `Bot::Spawn`,
//! `Bot::Save`, `Bot::Camp` and `Bot::Depop` (zone/bot.cpp, zone/bot_database.cpp).

use std::sync::Arc;

use eq_db_repos::tables::bot_data::BotData;

use super::base_stats::{Stats, generate_base_stats};
use super::{BotState, db};
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::pod::cstr_u8;
use crate::{Server, unix_now};

/// `Deity::Agnostic1`
const DEITY_AGNOSTIC1: u32 = 396;
/// `Chat::White`
const CHAT_WHITE: u32 = 0;

/// `Bot::CreateDefaultNPCTypeStructForBot` (bot.cpp:762) then `Bot::FillNPCTypeStruct` (bot.cpp:671) with
/// what `BotDatabase::LoadBot` passes: the saved stats of `bot_data` (`str`, `ac`, the resists ...) are
/// not read back, the defaults of the first struct are (upstream quirk); `hp` and `mana` are.
#[allow(clippy::field_reassign_with_default)] // the C++ assigns field by field, in this order
pub fn npc_type_for_bot(e: &BotData) -> NpcType {
    let mut t = NpcType::default();
    // strn0cpy into char[64]
    t.name = e.name.chars().take(63).collect();
    t.lastname = e.last_name.chars().take(63).collect();
    t.current_hp = e.hp;
    t.max_hp = e.hp;
    t.size = e.size;
    t.runspeed = 1.25;
    t.gender = e.gender as u8;
    t.race = e.race as u16;
    t.class_ = e.class_ as u8;
    t.bodytype = 1;
    t.deity = DEITY_AGNOSTIC1;
    t.level = e.level;
    t.npc_spells_id = e.spells_id;
    t.haircolor = e.hair_color as u8;
    t.beardcolor = e.beard_color as u8;
    t.eyecolor1 = e.eye_color_1 as u8;
    t.eyecolor2 = e.eye_color_2 as u8;
    t.hairstyle = e.hair_style as u8;
    t.luclinface = e.face as u8;
    t.beard = e.beard as u8;
    t.drakkin_heritage = e.drakkin_heritage as u32;
    t.drakkin_tattoo = e.drakkin_tattoo as u32;
    t.drakkin_details = e.drakkin_details as u32;
    t.trackable = true;
    t.maxlevel = e.level;
    t.show_name = true;
    t.skip_global_loot = true;
    // stuck_behavior = Ground (0)
    let c = &mut t.combat;
    c.ac = 12;
    c.atk = 75;
    c.strength = 75;
    c.stamina = 75;
    c.dexterity = 75;
    c.agility = 75;
    c.intelligence = 75;
    c.wisdom = 75;
    c.charisma = 75;
    c.mana = e.mana;
    // MR FR CR PR DR Corrup
    c.resists = [25, 25, 25, 15, 15, 15, 0];
    c.hp_regen = 1;
    c.mana_regen = 1;
    t
}

/// The `Bot` that `BotDatabase::LoadBot` builds from a `bot_data` row and its stance row (bot.cpp:139-250,
/// bot_database.cpp:387-455): not yet in the entity list.
pub fn bot_from_data(e: &BotData, stance: Option<u8>) -> Npc {
    let mut t = npc_type_for_bot(e);
    // Bot::GenerateBaseStats (called by both constructors): the class and race bonuses on the base stats,
    // the class spell list (`SetBotSpellID`) and the race's size; no aggro or assist range
    let base_ac = t.combat.ac;
    let c = &mut t.combat;
    let base = Stats {
        str_: c.strength,
        sta: c.stamina,
        dex: c.dexterity,
        agi: c.agility,
        wis: c.wisdom,
        int_: c.intelligence,
        cha: c.charisma,
        atk: c.atk,
        mr: c.resists[0],
        fr: c.resists[1],
        dr: c.resists[4],
        pr: c.resists[3],
        cr: c.resists[2],
        corrup: c.resists[5],
    };
    let (s, spell_id, size) = generate_base_stats(t.class_, t.race, t.size, base);
    c.strength = s.str_;
    c.stamina = s.sta;
    c.dexterity = s.dex;
    c.agility = s.agi;
    c.wisdom = s.wis;
    c.intelligence = s.int_;
    c.charisma = s.cha;
    c.atk = s.atk;
    c.resists = [s.mr, s.fr, s.cr, s.pr, s.dr, s.corrup, 0];
    t.npc_spells_id = spell_id;
    t.size = size;
    t.aggroradius = 0;
    t.assistradius = 0;
    let t = Arc::new(t);
    let mut n = Npc::new(t, 0, [0.0; 4], None);
    // Mob::Mob: the clean name (the C++ strcpy(name, GetCleanName()) in the constructor)
    n.name = eq_db_repos::latin1_encode(&e.name);
    n.name.truncate(63);
    // Bot::Bot: SetExtraHaste of the saved column
    n.extra_haste = e.extra_haste;
    n.bot = Some(Box::new(BotState {
        bot_id: e.bot_id,
        owner_character_id: e.owner_id,
        owner: None,
        spells_id: spell_id,
        last_zone_id: e.zone_id as u16,
        last_total_play_time: f64::from(e.time_spawned),
        start_total_play_time: unix_now(),
        base_race: e.race as u16,
        base_gender: e.gender as u8,
        surname: e.last_name.clone(),
        title: e.title.clone(),
        suffix: e.suffix.clone(),
        // LoadStance: SetDefaultBotStance, then the saved row
        stance: stance.unwrap_or_else(|| BotState::default_stance(e.class_ as u8)),
        base,
        base_ac,
        worn: vec![],
        closed_slots: vec![],
        process: Default::default(),
        show_helm: true,
        spawn_status: false,
        expansion_bitmask: e.expansion_bitmask,
        heroic_buckets: Default::default(),
        orders: Default::default(),
        // Bot::Bot: `_castedSpellType` and `_tempSpellType` start at UINT16_MAX
        spell_ai: crate::bot::spells::state::BotSpellAi {
            casted_spell_type: u16::MAX,
            temp_spell_type: u16::MAX,
            ..Default::default()
        },
        blocked_buffs: vec![],
        base_settings: Default::default(),
        inspect_message: String::new(),
        raid: Default::default(),
        calc: Default::default(),
    }));
    // NPC::NPC for a bot (npc.cpp:334): `Bot::AI_Bot_Init` (no roambox: a fresh `Npc` has none) and
    // `Bot::AI_Bot_Start` (the autocast timer is the spell AI's, started when the spell lists load; the guard spot
    // is where the bot stands now). `Bot::AI_Stop` is the depop: the AI has nothing else to stop.
    n.save_guard_spot(n.position);
    n
}

impl BotState {
    /// `Bot::GetTotalPlayTime`
    pub fn total_play_time(&self, now: i64) -> u32 {
        ((now - self.start_total_play_time) as f64 + self.last_total_play_time) as u32
    }
}

impl Server {
    /// `Bot::LoadBot(bot_id)`: None for id 0, no row or a failed read.
    pub async fn bot_load(&mut self, bot_id: u32) -> Option<Npc> {
        let e = db::find_bot(&self.db, bot_id).await?;
        let stance = db::load_stance(&self.db, bot_id).await;
        let mut n = bot_from_data(&e, stance);
        // EquipBot / LoadItems: the worn items; an unknown item id is logged and skipped
        // Guard: a bot spawned without items it could not read has them written over by the next
        // item given to it
        let rows = db::load_item_rows(&self.db, bot_id).await?;
        let ids = rows.iter().map(|r| r.item_id).collect();
        if crate::db::unread(self.load_items(ids)).await.1 {
            return None;
        }
        let b = n.bot.as_deref_mut()?;
        for r in rows {
            match self.get_item(r.item_id) {
                Some(item) => {
                    let inst = self.bot_instance_from_row(&item, &r);
                    // EquipBot / BotAddEquipItem: equipment[] only for a slot that shows (a material slot); the item
                    // bonuses and the light are made from the inventory (`Npc::item_source`)
                    if crate::inventory_profile::InventoryProfile::calc_material_from_slot(
                        r.slot_id as i16,
                    ) != 255
                        && let Some(e) = n.equipment.get_mut(r.slot_id as usize)
                    {
                        *e = Some(item.clone());
                    }
                    // LoadItems: 32767 is unlimited (-1) unless it counts a stack, no charges of a stack is one
                    let charges = if r.inst_charges == i16::MAX as u16 && item.Stackable == 0 {
                        -1
                    } else if r.inst_charges == 0 && item.Stackable != 0 {
                        1
                    } else {
                        r.inst_charges as i16
                    };
                    b.worn.push(super::WornItem {
                        slot: r.slot_id as i16,
                        item,
                        color: r.inst_color,
                        inst: Some(std::sync::Arc::new(inst)),
                        charges,
                    });
                }
                None => crate::log!(
                    Error,
                    "Warning: bot_id [{}] has an invalid item_id [{}] in slot_id [{}]",
                    bot_id,
                    r.item_id,
                    r.slot_id
                ),
            }
        }
        // LoadBuffs (the effects that need the zone, e.g. illusions and procs, are applied at spawn)
        let rows = super::buffs::load_rows(&self.db, bot_id).await;
        if !rows.is_empty() {
            n.mob.buffs.slots = super::buffs::load_slots(&rows, &self.spells);
        }
        // Bot::Bot: LoadInspectMessage
        if let Some(m) = db::load_inspect_message(&self.db, bot_id).await
            && let Some(b) = n.bot.as_deref_mut()
        {
            b.inspect_message = m;
        }
        Some(n)
    }

    /// `Bot::Save` for a bot that has a `bot_data` row (`SaveBot`, `SaveStance`; buffs, timers and settings
    /// come with their phases). `bot` is the entity id.
    pub async fn bot_save(&mut self, bot: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return false;
        };
        let Some(b) = n.bot.as_deref() else {
            return false;
        };
        // no owner: Bot::Save returns false before it writes
        let (bot_id, stance) = (b.bot_id, b.stance);
        if b.owner.is_none() {
            return false;
        }
        // SaveBot: the row must exist
        let Some(mut e) = db::find_bot(&self.db, bot_id).await else {
            return false;
        };
        let Some(n) = self.entity.npcs.get(&bot) else {
            return false;
        };
        let b = n.bot.as_deref().expect("a bot");
        let t = &n.npc_type;
        e.owner_id = b.owner_character_id;
        e.spells_id = b.spells_id;
        e.name = String::from_utf8_lossy(&cstr_u8(&n.name)).into_owned();
        e.last_name = String::from_utf8_lossy(&n.lastname).into_owned();
        e.title = b.title.clone();
        e.suffix = b.suffix.clone();
        e.zone_id = b.last_zone_id as i16;
        e.gender = b.base_gender as i8;
        e.race = b.base_race as i16;
        e.class_ = n.class_ as i8;
        e.level = n.level;
        e.last_spawn = unix_now() as u32;
        e.time_spawned = b.total_play_time(unix_now());
        e.size = n.size;
        e.face = i32::from(t.luclinface);
        e.hair_color = i32::from(t.haircolor);
        e.hair_style = i32::from(t.hairstyle);
        e.beard = i32::from(t.beard);
        e.beard_color = i32::from(t.beardcolor);
        e.eye_color_1 = i32::from(t.eyecolor1);
        e.eye_color_2 = i32::from(t.eyecolor2);
        e.drakkin_heritage = t.drakkin_heritage as i32;
        e.drakkin_tattoo = t.drakkin_tattoo as i32;
        e.drakkin_details = t.drakkin_details as i32;
        e.ac = b.base_ac as i16;
        e.atk = b.base.atk;
        e.hp = n.current_hp;
        e.mana = n.mana;
        e.str = b.base.str_;
        e.sta = b.base.sta;
        e.cha = b.base.cha;
        e.dex = b.base.dex;
        e.int_ = b.base.int_;
        e.agi = b.base.agi;
        e.wis = b.base.wis;
        e.magic = b.base.mr as i16;
        e.fire = b.base.fr as i16;
        e.cold = b.base.cr as i16;
        e.poison = b.base.pr as i16;
        e.disease = b.base.dr as i16;
        e.corruption = b.base.corrup as i16;
        e.expansion_bitmask = self.bot_expansions(b);
        // UpdateOne counts matched rows (CLIENT_FOUND_ROWS): false for no row
        let saved = {
            let Ok(mut c) = self.db.conn().await else {
                return false;
            };
            use eq_db_repos::tables::bot_data::BotData as D;
            matches!(self.db.repo::<D>().update_one(&mut c, &e).await, Ok(n) if n > 0)
        };
        if !saved {
            return false;
        }
        // "All of these continue to process if any fail": SaveBuffs, SaveTimers (B6), SaveStance, settings
        if let Some(n) = self.entity.npcs.get(&bot) {
            let rows = super::buffs::save_rows(bot_id, &n.mob.buffs.slots, &self.spells);
            super::buffs::save(&self.db, bot_id, rows).await;
        }
        db::save_stance(&self.db, bot_id, stance).await;
        // Bot::Save: SaveBotSettings (the spell lists and the settings of the bot)
        self.bot_save_settings(bot).await;
        self.bot_save_timers(bot).await;
        self.bot_save_blocked_buffs(bot).await;
        // `if (!SavePet()) bot_owner->Message(Chat::White, "Failed to save pet for '%s'", GetCleanName())`
        if !self.bot_save_pet(bot).await {
            let name = self.bot_name_of(bot);
            let owner = self
                .entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .and_then(|b| b.owner);
            if let Some(c) = owner.and_then(|o| self.entity.clients.get_mut(&o)) {
                c.message(CHAT_WHITE, &format!("Failed to save pet for '{name}'"));
            }
        }
        true
    }

    /// `Bot::Spawn(botCharacterOwner)` for a loaded, not yet spawned bot `n`: false when the bot has no id
    /// or owner, or `owner` is not its owner (bot.cpp:3617-3740). Returns the new entity id.
    ///
    /// Done so far: the save and its messages, the position and facing of the owner, the entity list and the
    /// spawn packet. Not yet: wear changes (B4), group and raid links (B7), the timers.
    /// `Mob::CheckHeroicBonusesDataBuckets` for a bot (`GetScopedBucketKeys`: its `bot_id`): the buckets that scale the
    /// heroic stats, read at spawn and on each tic (C++: at every `CalcBonuses`) when
    /// `Character:HeroicStatsUseDataBucketsToScale` is on (a value that is not a number reads 0). Only a change makes the
    /// item bonuses be worked out again.
    pub(crate) async fn bot_load_heroic_buckets(&mut self, id: u16, bot_id: u32) {
        if !self.rules.b("Character:HeroicStatsUseDataBucketsToScale") {
            return;
        }
        let buckets = read_heroic_buckets(self.db.clone(), bot_id).await;
        self.bot_set_heroic_buckets(id, buckets);
    }

    /// The buckets a bot scales its heroic stats with; only a change makes its item bonuses be worked out again.
    pub(crate) fn bot_set_heroic_buckets(
        &mut self,
        id: u16,
        buckets: std::collections::HashMap<String, f32>,
    ) {
        if let Some(n) = self.entity.npcs.get_mut(&id)
            && let Some(b) = n.bot.as_deref_mut()
            && b.heroic_buckets != buckets
        {
            b.heroic_buckets = buckets;
            n.item_key = 0;
        }
    }

    pub async fn bot_spawn(&mut self, mut n: Npc, owner: u16) -> Option<u16> {
        let (bot_id, owner_cid, name) = {
            let b = n.bot.as_deref()?;
            (b.bot_id, b.owner_character_id, n.name.clone())
        };
        let c = self.entity.clients.get(&owner)?;
        if bot_id == 0 || owner_cid == 0 || c.character_id != owner_cid {
            return None;
        }
        let pos = c.position;
        // the hit counters read this from the cache, outside async code
        let counter = crate::bot::commands::manage::OPTION_BUFF_COUNTER;
        let on = self.owner_option(owner_cid, counter).await;
        self.bot_commands
            .owner_opts
            .insert((owner_cid, counter), on);
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id) as u16;
        n.name = name;
        {
            let b = n.bot.as_deref_mut()?;
            b.owner = Some(owner);
            // _lastZoneId = GetZoneID()
            b.last_zone_id = zone_id;
            // m_auto_save_timer.Start(Bots:AutosaveIntervalSeconds * 1000)
            b.process
                .auto_save
                .start((self.rules.i("Bots:AutosaveIntervalSeconds") as u32).wrapping_mul(1000));
        }
        // helmtexture = 0; texture = 0 (propagates to FillSpawnStruct)
        n.helmtexture = 0;
        n.texture = 0;
        n.targetable = true;
        // m_Position.x/y/z of the owner; FaceTarget(owner): RotateToWalking
        n.position[0] = pos[0];
        n.position[1] = pos[1];
        n.position[2] = pos[2];
        let to = eq_map::position::calculate_heading_angle_between_positions(
            n.position[0],
            n.position[1],
            pos[0],
            pos[1],
        );
        if n.position[3] != to {
            crate::movement::rotate_to(&mut n, to, crate::movement::Mode::Walking);
        }
        // the Save happens first in the C++, on the bot as loaded; the entity id is not part of it, so
        // the row is written from the entity after it is in the list (the packets queue nothing before)
        let has_buffs = n.mob.buffs.slots.iter().any(Option::is_some);
        let id = self.add_bot(n);
        if has_buffs {
            self.recalculate_buffs(id);
        }
        self.bot_rise_from_death(id).await;
        // Bot::Bot: `LoadDefaultBotSettings` (and for a loaded bot `LoadBotSettings`) come before the Save of Spawn, so
        // the Save writes the bot's settings, not an empty set
        self.bot_load_spell_settings(id).await;
        let saved = self.bot_save(id).await;
        let text = format!(
            "{} {}",
            self.entity
                .npcs
                .get(&id)
                .map(|n| String::from_utf8_lossy(&n.name).into_owned())
                .unwrap_or_default(),
            if saved { "saved." } else { "save failed!" }
        );
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            c.message(CHAT_WHITE, &text);
        }
        // Bot::Spawn: LoadDefaultBotSettings / LoadBotSettings (spell types), LoadBotSpellSettings, AI_AddBotSpells;
        // the owner is told when the bot has no spells (bot.cpp:3666)
        self.bot_load_spell_settings(id).await;
        self.bot_load_blocked_buffs(id).await;
        self.bot_load_aas(id);
        self.bot_load_heroic_buckets(id, bot_id).await;
        if !self.bot_load_spell_lists(id).await {
            let text = format!(
                "Failed to load spells for '{}' (ID {}).",
                {
                    String::from_utf8_lossy(
                        &self
                            .entity
                            .npcs
                            .get(&id)
                            .map(|n| n.name.clone())
                            .unwrap_or_default(),
                    )
                    .into_owned()
                },
                bot_id
            );
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message(CHAT_WHITE, &text);
            }
        }
        // Load pet
        self.bot_load_pet(id).await;
        // `if (IsBotRanged()) ChangeBotRangedWeapons(true)`
        if self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.base_settings.ranged)
        {
            self.bot_change_ranged_weapons(id, true);
        }
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spawn_status = true;
        }
        Some(id)
    }

    /// `Bot::Bot` (bot.cpp:448): a bot loaded with no hit points left (it was camped dead) loses its buffs
    /// (`Spells:BuffsFadeOnDeath`) and comes back with `Bots:ResurrectionSickness` (a fifth of its HP, no mana, and the
    /// sickness spell on itself: the old race one for a barbarian, dwarf, troll or ogre with
    /// `Bots:OldRaceRezEffects`), else with a twentieth of its HP, mana and endurance.
    async fn bot_rise_from_death(&mut self, bot: u16) {
        const RACE_BARBARIAN: u16 = 2;
        const RACE_DWARF: u16 = 8;
        const RACE_TROLL: u16 = 9;
        const RACE_OGRE: u16 = 10;
        let Some(n) = self.entity.npcs.get(&bot).filter(|n| n.current_hp <= 0) else {
            return;
        };
        let old_race = matches!(n.race, RACE_BARBARIAN | RACE_DWARF | RACE_TROLL | RACE_OGRE);
        // `CalcBotStats(false)` comes first in the constructor: the maximums are the calculated ones, not the row's
        self.bot_calc_vitals(bot);
        if self.rules.b("Spells:BuffsFadeOnDeath") {
            self.fade_non_persist_buffs(bot);
        }
        let sickness = if self.rules.b("Bots:ResurrectionSickness") {
            let spell = if self.rules.b("Bots:OldRaceRezEffects") && old_race {
                self.rules.i("Bots:OldResurrectionSicknessSpell")
            } else {
                self.rules.i("Bots:ResurrectionSicknessSpell")
            };
            Some(spell)
        } else {
            None
        };
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            match sickness {
                Some(_) => {
                    n.current_hp = n.max_hp / 5;
                    n.mob.mana = 0;
                }
                None => {
                    n.current_hp = n.max_hp / 20;
                    n.mob.mana = n.max_mana / 20;
                    n.mob.endurance = n.max_end / 20;
                }
            }
        }
        // the spawn packet `add_bot` queued says 0 percent: it says what the bot rose with
        let ratio = self.entity.npcs.get(&bot).map(|n| n.hp_ratio());
        if let Some(ratio) = ratio {
            for ns in self.npcs.spawn_queue.iter_mut() {
                if u16::try_from({ ns.spawn.spawnId }).is_ok_and(|id| id == bot) {
                    ns.spawn.curHp = ratio;
                }
            }
        }
        if let Some(spell) = sickness.and_then(|s| u16::try_from(s).ok()) {
            self.spell_on_target(bot, bot, spell).await;
        }
    }

    /// `EntityList::AddBot(bot, send_spawn_packet = true, dont_queue = true)` (entity.cpp): an id, no name
    /// uniqueing and no NPC scaling; the spawn packet goes out with the next spawn queue flush.
    pub fn add_bot(&mut self, mut n: Npc) -> u16 {
        let id = self.entity.get_free_id();
        n.id = id;
        n.spawned = true;
        self.ai_init_gates(id);
        let ns = n.fill_spawn_struct(None, self.rules.b("Character:AllowCrossClassTrainers"));
        self.npcs.spawn_queue.push(ns);
        if self.npcs.ts_first_spawn.is_none() {
            self.npcs.ts_first_spawn = Some(crate::timer::current_time());
        }
        self.entity.npcs.insert(id, n.into());
        // EntityList::AddBot: EVENT_SPAWN (before SetSpawned)
        self.quest_event_npc(crate::quest::Event::Spawn, id, None, "", 0, &[]);
        id
    }

    /// `Bot::Depop` (bot.cpp:3595) for the part that exists so far: the pet goes (a charmed one is let go), the
    /// owner link goes and the entity is marked for removal (`NPC::Depop(false)`).
    pub fn bot_depop(&mut self, bot: u16) {
        self.depop_pet_of(bot);
        if let Some(n) = self.entity.npcs.get_mut(&bot)
            && let Some(b) = n.bot.as_deref_mut()
        {
            b.owner = None;
            b.owner_character_id = 0;
            n.p_depop = true;
        }
    }

    /// The end of `Bot::Damage` (bot.cpp:5036): every bot of the damaged bot's group that does not have `from` on its
    /// hate list and may attack it puts it there (hate 1).
    pub(crate) fn bot_group_aggro(&mut self, bot: u16, from: u16) {
        let Some(name) = self
            .entity
            .npcs
            .get(&bot)
            .map(|n| eq_db_repos::latin1_decode(&n.name))
        else {
            return;
        };
        let Some(g) = self.groups.get_group_by_client_name(&name) else {
            return;
        };
        let members: Vec<u16> = g
            .members
            .iter()
            .filter_map(|m| {
                self.entity
                    .npcs
                    .values()
                    .find(|n| {
                        n.bot.is_some()
                            && eq_db_repos::latin1_decode(&n.name).eq_ignore_ascii_case(&m.name)
                    })
                    .map(|n| n.id)
            })
            .collect();
        for m in members {
            let known = self
                .entity
                .npcs
                .get(&m)
                .is_some_and(|n| n.combat.hate.contains(from));
            // `members[i]->IsAttackAllowed(from)`
            if !known
                && self.attack_allowed(m, from)
                && let Some(n) = self.entity.npcs.get_mut(&m)
            {
                n.combat.hate.add(from, 1, 0);
            }
        }
    }

    /// The part of `Bot::Death` (bot.cpp:4944) after `NPC::Death`: the owner's death marquee, the heal rotation member
    /// pool, then `Zone()` (save and depop; the corpse an NPC death makes does not exist for a bot with an owner).
    /// Not yet: `EVENT_DEATH_COMPLETE` (B8) and the group's `MemberZoned` (B7).
    pub(crate) async fn bot_death(
        &mut self,
        bot: u16,
        killer: u16,
        hit: &eq_formulas::combat::DamageHitInfo,
        spell: Option<u16>,
    ) {
        let Some(owner) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
        else {
            return;
        };
        let cid = self
            .entity
            .clients
            .get(&owner)
            .map_or(0, |c| c.character_id);
        if cid != 0
            && self
                .owner_option(cid, crate::bot::commands::manage::OPTION_DEATH_MARQUEE)
                .await
        {
            let name = eq_db_repos::latin1_decode(&self.clean_name(bot));
            let text = if self.entity.npcs.contains_key(&killer)
                || self.entity.clients.contains_key(&killer)
            {
                format!(
                    "{name} has been slain by {}",
                    eq_db_repos::latin1_decode(&self.clean_name(killer))
                )
            } else {
                format!("{name} has been slain")
            };
            if let Some(b) = crate::czww::marquee_packet(0, 510, 0, 1000, 3000, &text)
                && let Some(c) = self.entity.clients.get_mut(&owner)
            {
                c.queue(eq_rof2::ops::OP_Marquee, b);
            }
        }
        self.bot_leave_heal_rotation_member_pool(bot);
        // EVENT_DEATH_COMPLETE of the bot's script: the killer, the damage, the spell and the skill
        let data = format!(
            "{killer} {} {} {}",
            hit.damage_done,
            spell.unwrap_or(0xFFFF),
            hit.skill
        );
        let init = self.mob_entref(killer);
        self.quest_event_npc(crate::quest::Event::DeathComplete, bot, init, &data, 0, &[]);
        // Zone(): Save, Depop
        self.bot_camp(bot, true).await;
    }

    /// `Bot::BotOrderCampAll(c, class_id)` (bot.cpp:5723): every bot of the owner (of the class, when one is given) camps.
    pub async fn bot_order_camp_all(&mut self, owner: u16, class_id: u8) {
        let Some(cid) = self.entity.clients.get(&owner).map(|c| c.character_id) else {
            return;
        };
        let bots: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| {
                n.bot
                    .as_deref()
                    .is_some_and(|b| b.owner_character_id == cid)
                    && (class_id == 0 || n.class_ == class_id)
            })
            .map(|(&id, _)| id)
            .collect();
        for b in bots {
            self.bot_camp(b, true).await;
        }
    }

    /// `Bot::Camp(save_to_database)` (bot.cpp:6981): the bot sits, leaves its heal rotation, is saved when asked,
    /// then zones when it is in a group or a raid (`Bot::Zone`: saved again, then depopped), else depops.
    pub async fn bot_camp(&mut self, bot: u16, save_to_database: bool) {
        // Sit(): the bot stops and sits down
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            n.appearance = 1;
        }
        self.send_appearance(
            bot,
            crate::npc::APPEARANCE_ANIMATION,
            crate::npc::appearance_value(1),
            false,
        );
        self.bot_leave_heal_rotation_member_pool(bot);
        if save_to_database {
            self.bot_save(bot).await;
        }
        let name = self.mob_latin1_name(bot).unwrap_or_default();
        if self.groups.get_group_by_client_name(&name).is_some() || self.raid_id_of(&name).is_some()
        {
            self.bot_zone(bot).await;
        } else {
            self.bot_depop(bot);
        }
    }
}

/// The heroic scaling buckets of a bot, by name (a type-erased `Send` future: the callers sit in the async recursion of
/// the zone's passes).
pub(crate) fn read_heroic_buckets(
    db: crate::db::Db,
    bot_id: u32,
) -> std::pin::Pin<
    Box<dyn std::future::Future<Output = std::collections::HashMap<String, f32>> + Send>,
> {
    Box::pin(async move {
        let mut buckets = std::collections::HashMap::new();
        for name in crate::zone_entry::HEROIC_BUCKETS {
            let v = crate::data_bucket::bot_bucket_get(&db, bot_id, name).await;
            if let Ok(f) = v.trim().parse::<f32>() {
                buckets.insert(name.to_string(), f);
            }
        }
        buckets
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Client;
    use crate::itest;

    fn row() -> BotData {
        BotData {
            bot_id: 7,
            owner_id: 42,
            spells_id: 3001,
            name: "Warbot".into(),
            last_name: "of Tests".into(),
            zone_id: 5,
            gender: 1,
            race: 2,
            class_: 1,
            level: 20,
            time_spawned: 100,
            size: 6.0,
            face: 3,
            hp: 500,
            mana: 80,
            extra_haste: 30,
            // the saved stats LoadBot does not read back
            str: 200,
            ac: 99,
            magic: 77,
            ..Default::default()
        }
    }

    /// bot.cpp:671-760 (`FillNPCTypeStruct`) with bot_database.cpp:395-436 (`LoadBot` passes the stats of
    /// `CreateDefaultNPCTypeStructForBot`, not the row's).
    #[test]
    fn the_npc_type_takes_hp_and_mana_from_the_row_and_the_stats_from_the_defaults() {
        let t = npc_type_for_bot(&row());
        assert_eq!((t.current_hp, t.max_hp, t.combat.mana), (500, 500, 80));
        assert_eq!((t.combat.ac, t.combat.strength, t.combat.atk), (12, 75, 75));
        assert_eq!(t.combat.resists, [25, 25, 25, 15, 15, 15, 0]);
        assert_eq!((t.bodytype, t.deity, t.runspeed), (1, 396, 1.25));
        assert_eq!(
            (t.race, t.class_, t.gender, t.level, t.maxlevel),
            (2, 1, 1, 20, 20)
        );
        assert_eq!(t.npc_spells_id, 3001);
        assert!(t.trackable && t.show_name && t.skip_global_loot);
    }

    /// bot.cpp:139-250 and bot_database.cpp:445-452 (`LoadBot`), `LoadStance` (bot_database.cpp).
    #[test]
    fn a_loaded_bot_keeps_its_row_and_stance() {
        let n = bot_from_data(&row(), None);
        let b = n.bot.as_deref().unwrap();
        assert_eq!((b.bot_id, b.owner_character_id, b.last_zone_id), (7, 42, 5));
        assert_eq!(b.stance, crate::bot::stance::AGGRESSIVE); // a warrior without a stance row
        assert_eq!(b.surname, "of Tests");
        assert!(!b.spawn_status && b.owner.is_none());
        assert_eq!(bot_from_data(&row(), Some(7)).bot.unwrap().stance, 7);
        // GenerateBaseStats: a dwarf warrior: +10 str +15 (race), the class spell list, the dwarf's size
        assert_eq!(n.npc_type.combat.strength, 75 + 10 + 28); // the row is a barbarian warrior
        let mut dwarf = row();
        dwarf.race = 8;
        let d = bot_from_data(&dwarf, None);
        assert_eq!(
            (
                d.npc_type.combat.strength,
                d.npc_type.size,
                d.npc_type.npc_spells_id
            ),
            (100, 4.0, 3001)
        );
        // Save writes the base stats, not these
        assert_eq!(
            (
                d.bot.as_deref().unwrap().base.str_,
                d.bot.as_deref().unwrap().base_ac
            ),
            (75, 12)
        );
        assert_eq!(n.name, b"Warbot");
        assert_eq!(n.extra_haste, 30);
    }

    /// bot.cpp:3617-3740 `Spawn`: only the owner spawns it, at the owner's position; bot.cpp:3816-3840
    /// `FillSpawnStruct`: a player-like spawn (NPC 0, is_npc 0, no guild); bot.cpp:3595 `Depop`.
    #[tokio::test]
    async fn spawn_places_the_bot_at_its_owner_and_camp_removes_the_link() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.character_id = 42;
        c.position = [10.0, 20.0, 30.0, 0.0];
        let owner = s.entity.add_client(c);
        let mut other = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        other.character_id = 43;
        let stranger = s.entity.add_client(other);
        assert!(
            s.bot_spawn(bot_from_data(&row(), None), stranger)
                .await
                .is_none()
        );
        let id = s
            .bot_spawn(bot_from_data(&row(), None), owner)
            .await
            .unwrap();
        let n = &s.entity.npcs[&id];
        assert_eq!(&n.position[..3], &[10.0, 20.0, 30.0]);
        assert_eq!(n.bot.as_deref().unwrap().owner, Some(owner));
        // LoadDefaultBotSettings: the spell type settings of the class and stance; no database, no spell list
        let ai = &n.bot.as_deref().unwrap().spell_ai;
        assert_eq!(ai.type_settings.len(), 58);
        assert!(ai.lists.is_none() && !ai.has_spells());
        assert!(s.entity.clients[&owner].outbox.iter().any(|(_, b)| {
            String::from_utf8_lossy(b).contains("Failed to load spells for 'Warbot' (ID")
        }));
        assert!(n.bot.as_deref().unwrap().spawn_status);
        let ns = n.fill_spawn_struct(None, false);
        let sp = &ns.spawn;
        assert_eq!(
            (sp.NPC, sp.is_npc, sp.is_pet, { sp.guildID }),
            (0, 0, 0, 0xFFFF_FFFF)
        );
        assert_eq!((sp.showhelm, sp.show_name, sp.guildrank), (1, 1, 0));
        assert_eq!(crate::pod::cstr(&sp.lastName), b"of Tests");
        // bot.cpp:8249 CheckDataBucket: with no bucket on the bot or its owner the check fails; without an owner it
        // compares the empty value (so "not equal" passes: kept)
        assert!(!s.bot_check_data_bucket(id, "k", "v", 1).await);
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = None;
        assert!(s.bot_check_data_bucket(id, "k", "v", 1).await);
        assert!(!s.bot_check_data_bucket(id, "k", "v", 0).await);
        // no database in the test: the save fails and says so
        s.bot_camp(id, false).await;
        let b = s.entity.npcs[&id].bot.as_deref().unwrap();
        assert_eq!((b.owner, b.owner_character_id), (None, 0));
        assert!(s.entity.npcs[&id].p_depop);
    }

    /// bot.cpp:3842-3886 `FillSpawnStruct`: materials of slots 0..6 are read by inventory slot number (a
    /// charm in slot 0 shows as texture 0: upstream quirk); the weapons take the digits of their IDFile.
    #[test]
    fn worn_items_fill_the_equipment_of_the_spawn_packet() {
        let mut n = bot_from_data(&row(), None);
        let mut charm: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        charm.Material = 9;
        charm.Color = 0x00ff00;
        let mut sword: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        crate::pod::strcpy(&mut sword.IDFile, b"IT63");
        let b = n.bot.as_deref_mut().unwrap();
        b.worn.push(crate::bot::WornItem {
            slot: 0,
            item: Arc::new(charm),
            color: 0,
            inst: None,
            charges: 1,
        });
        b.worn.push(crate::bot::WornItem {
            slot: 13,
            item: Arc::new(sword),
            color: 5,
            inst: None,
            charges: 1,
        });
        let ns = n.fill_spawn_struct(None, false);
        let e = &ns.spawn.equipment;
        assert_eq!({ e.Slot[0].Material }, 9);
        assert_eq!({ ns.spawn.equipment_tint.Slot[0].Color }, 0x00ff00);
        assert_eq!({ e.Slot[7].Material }, 63);
        assert_eq!({ ns.spawn.equipment_tint.Slot[7].Color }, 5);
    }

    /// spell_effects.cpp:7100: the owner's buff counter option.
    #[tokio::test]
    async fn the_owner_sees_the_hits_left_on_a_bots_buff() {
        let (mut s, owner, _) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&owner).unwrap().character_id = 42;
        s.bot_commands.owner_opts.insert((42, 7), true);
        let mut spell = crate::spell_data::SpellData::from_row(Default::default(), 600);
        spell.name = "Rune".into();
        spell.numhits_type = 6;
        s.spells.insert_for_test(spell);
        let bot = s
            .bot_spawn(bot_from_data(&row(), None), owner)
            .await
            .unwrap();
        s.buffs_mut(bot).unwrap().slots = vec![Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 600,
                numhits: 3,
                ..Default::default()
            },
            caster: bot,
        })];
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.check_numhits_type(bot, 6);
        let said = s.entity.clients[&owner]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_Marquee)
            .expect("a marquee");
        assert!(said.1[24..].ends_with(b" has [2] hits remaining on 'Rune'\0"));
    }

    /// bot.cpp:4944 `Bot::Death`: the owner's death marquee, then the bot leaves (no corpse stays).
    #[tokio::test]
    async fn a_dead_bot_leaves_with_a_marquee_for_its_owner() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&owner).unwrap().character_id = 42;
        s.bot_commands.owner_opts.insert(
            (42, crate::bot::commands::manage::OPTION_DEATH_MARQUEE),
            true,
        );
        let bot = s
            .bot_spawn(bot_from_data(&row(), None), owner)
            .await
            .unwrap();
        s.entity.npcs.get_mut(&bot).unwrap().current_hp = 0;
        let hit = eq_formulas::combat::DamageHitInfo::default();
        s.npc_death(bot, npc, &hit, None, None).await;
        assert!(!s.entity.npcs.contains_key(&bot));
        assert!(s.entity.corpses.is_empty());
        let c = &s.entity.clients[&owner];
        assert!(
            c.outbox
                .iter()
                .any(|(_, b)| b.windows(14).any(|w| w == b"has been slain")),
            "the marquee"
        );
    }

    /// bot.cpp:5036: a hit on a bot makes its group's other bots take the attacker on their hate lists.
    #[tokio::test]
    async fn a_hit_on_a_bot_calls_its_groups_bots() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&owner).unwrap().character_id = 42;
        let owner_name = eq_db_repos::latin1_decode(&s.entity.clients[&owner].name);
        let mut ids = vec![];
        for (i, name) in ["Tankbot", "Healbot"].into_iter().enumerate() {
            let mut r = row();
            r.bot_id = 20 + i as u32;
            r.name = name.into();
            let id = s.bot_spawn(bot_from_data(&r, None), owner).await.unwrap();
            ids.push(id);
        }
        let mut g = crate::groups::Group::new(5, owner_name.clone());
        g.add_member(owner_name, 42, false);
        g.add_member("Tankbot".into(), 0, false);
        g.add_member("Healbot".into(), 0, false);
        s.groups.groups.insert(5, g);
        for id in &ids {
            s.entity
                .npcs
                .get_mut(id)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap()
                .owner = Some(owner);
        }
        s.bot_group_aggro(ids[0], npc);
        assert!(s.entity.npcs[&ids[1]].combat.hate.contains(npc));
    }

    /// bot.cpp:4002 `LevelBotWithClient` with `CalcBotStats`: the bots of a client that levelled take its level and
    /// their maximums follow (a heal on level only with `Bots:BotHealOnLevel`).
    #[tokio::test]
    async fn a_bot_follows_its_owner_to_a_new_level() {
        let (mut s, owner, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&owner).unwrap().character_id = 42;
        let bot = s
            .bot_spawn(bot_from_data(&row(), None), owner)
            .await
            .unwrap();
        s.entity.clients.get_mut(&owner).unwrap().level = 30;
        let before = s.entity.npcs[&bot].max_hp;
        s.bot_level_with_client(owner, 30, false);
        let n = &s.entity.npcs[&bot];
        assert_eq!(n.level, 30);
        assert!(n.max_hp > before, "{} > {before}", n.max_hp);
        assert!(n.current_hp <= n.max_hp);
    }

    /// aggro.cpp:766 `IsAttackAllowed` with bots: a bot fights NPCs and NPCs fight it; it never fights its owner or
    /// another bot, and its owner never fights it.
    #[tokio::test]
    async fn who_may_attack_a_bot() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&owner).unwrap().character_id = 42;
        let mut ids = vec![];
        for (i, name) in ["Onebot", "Twobot"].into_iter().enumerate() {
            let mut r = row();
            r.bot_id = 30 + i as u32;
            r.name = name.into();
            ids.push(s.bot_spawn(bot_from_data(&r, None), owner).await.unwrap());
        }
        assert!(s.attack_allowed(ids[0], npc), "bot vs NPC");
        assert!(s.attack_allowed(npc, ids[0]), "NPC vs bot");
        assert!(!s.attack_allowed(owner, ids[0]), "the owner's own bot");
        assert!(!s.attack_allowed(ids[0], owner), "a bot vs its owner");
        assert!(!s.attack_allowed(ids[0], ids[1]), "bot vs bot");
    }

    /// npc.cpp:334 `AI_Bot_Start`: a bot's guard spot is where it stands when built (heading 0 stored as 0.0001).
    #[test]
    fn a_new_bot_guards_the_spot_it_was_built_at() {
        let n = bot_from_data(&row(), None);
        assert_eq!(
            n.guard_point,
            [n.position[0], n.position[1], n.position[2], 0.0001]
        );
    }

    /// `Bot::Spawn` -> change -> `Bot::Camp` -> `Bot::LoadBot` -> `Bot::Spawn` against a real database: the
    /// `bot_data` row (level, name, spells id, hp), `bot_stances`, `bot_settings` and `bot_timers` are what the bot
    /// had when it was camped and the respawned bot has them back. Skips without `EQEMU_SERVER_DIR`.
    #[tokio::test]
    async fn a_bot_keeps_its_state_through_camp_and_respawn() {
        use crate::bot::spells::timers::BotTimer;
        let tables: &[(&str, &str)] = &[];
        itest::with_scratch(tables, |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            let mut c = db.conn().await.unwrap();
            db.repo::<BotData>()
                .insert_one(
                    &mut c,
                    BotData {
                        bot_id: 9,
                        owner_id: 42,
                        name: "Roundbot".into(),
                        class_: 1,
                        race: 1,
                        level: 10,
                        hp: 100,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            drop(c);
            let (mut s, owner, _npc) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            s.rules.set("Bots:Enabled", "true");
            s.entity.clients.get_mut(&owner).unwrap().character_id = 42;
            s.spells
                .insert_for_test(crate::spell_effects::tests::spell(901, 0, 1, 0, false));
            let n = s.bot_load(9).await.expect("the bot loads");
            let id = s.bot_spawn(n, owner).await.expect("the bot spawns");
            {
                let n = s.entity.npcs.get_mut(&id).unwrap();
                n.level = 12;
                n.mob.buffs.slots.push(Some(crate::buffs::Buff {
                    row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                        spell_id: 901,
                        caster_level: 30,
                        ticsremaining: 12,
                        ..Default::default()
                    },
                    caster: 0,
                }));
                let b = n.bot.as_deref_mut().unwrap();
                b.stance = crate::bot::stance::BALANCED;
                b.base_settings.ranged = true;
                b.spell_ai.timers.0.push(BotTimer {
                    timer_id: 3,
                    timer_value: crate::timer::current_time64() + 300_000,
                    recast_time: 600_000,
                    is_spell: true,
                    is_disc: false,
                    spell_id: 5,
                    is_item: false,
                    item_id: 0,
                });
            }
            s.bot_camp(id, true).await;
            // the rows
            let mut c = db.conn().await.unwrap();
            let level: u8 = db
                .repo::<BotData>()
                .find_one(&mut c, 9)
                .await
                .unwrap()
                .level;
            assert_eq!(level, 12, "bot_data");
            drop(c);
            assert_eq!(
                crate::bot::db::load_stance(&db, 9).await,
                Some(crate::bot::stance::BALANCED),
                "bot_stances"
            );
            // the respawn
            let n = s.bot_load(9).await.expect("the camped bot loads");
            let id2 = s.bot_spawn(n, owner).await.expect("the bot spawns again");
            let n = &s.entity.npcs[&id2];
            let b = n.bot.as_deref().unwrap();
            assert_eq!(n.level, 12);
            assert_eq!(b.stance, crate::bot::stance::BALANCED);
            assert!(b.base_settings.ranged, "bot_settings");
            let buff = n
                .mob
                .buffs
                .slots
                .iter()
                .flatten()
                .find(|b| b.row.spell_id == 901);
            assert_eq!(buff.map(|b| b.row.ticsremaining), Some(12), "bot_buffs");
            assert!(
                b.spell_ai
                    .timers
                    .0
                    .iter()
                    .any(|t| t.spell_id == 5 && t.timer_id == 3),
                "bot_timers"
            );
            // items that cannot be read are not "no items": the bot does not spawn without them
            let t = db.t("bot_inventories");
            let q = format!("ALTER TABLE {t} RENAME COLUMN slot_id TO gone");
            assert!(db.raw_ok(&q).await.is_some());
            assert!(s.bot_load(9).await.is_none());
        })
        .await;
    }

    /// bot.cpp:448: a bot camped dead comes back with a fifth of its HP and no mana (`Bots:ResurrectionSickness`), or a
    /// twentieth of both without.
    #[tokio::test]
    async fn a_bot_loaded_dead_rises_weak() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.character_id = 42;
        let owner = s.entity.add_client(c);
        let dead = |s: &mut crate::Server| {
            let mut n = bot_from_data(&row(), None);
            n.current_hp = 0;
            n.mob.mana = 80;
            let _ = s;
            n
        };
        s.rules.set("Bots:ResurrectionSickness", "false");
        let n = dead(&mut s);
        let id = s.bot_spawn(n, owner).await.unwrap();
        let (max_hp, max_mana) = (s.entity.npcs[&id].max_hp, s.entity.npcs[&id].max_mana);
        assert!(max_hp > 0);
        assert_eq!(s.entity.npcs[&id].current_hp, max_hp / 20);
        assert_eq!(s.entity.npcs[&id].mob.mana, max_mana / 20);
        s.bot_depop(id);
        s.entity.npcs.remove(&id);
        s.rules.set("Bots:ResurrectionSickness", "true");
        let n = dead(&mut s);
        let id = s.bot_spawn(n, owner).await.unwrap();
        assert_eq!(s.entity.npcs[&id].current_hp, s.entity.npcs[&id].max_hp / 5);
        assert_eq!(s.entity.npcs[&id].mob.mana, 0);
    }
}
