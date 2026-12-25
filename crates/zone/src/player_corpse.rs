//! Player corpses: the player parts of zone/corpse.cpp (Corpse::Corpse(Client*), MoveItemToCorpse,
//! Save/Delete/Bury, Process, Summon, CastRezz, CompleteResurrection, LoadCharacterCorpse,
//! SetRezTimer, CheckIsOwnerOnline), the corpse storage of zone/zonedb.cpp, the experience loss of
//! Client::Death (zone/attack.cpp), and the handlers of zone/client_packet.cpp / client.cpp /
//! client_process.cpp for OP_CorpseDrag, OP_CorpseDrop, OP_Consent, OP_ConsentDeny,
//! OP_RezzAnswer, Client::DragCorpses, Client::ConsentCorpses and Client::OPRezzAnswer. The
//! hover window (OP_RespawnWindow) is in respawn.rs.
//!
//! Looting a player corpse goes through corpse.rs (the loot packets are shared with NPC corpses).
//!
//! Not ported: Become-NPC corpses, the corpse light, the quest events of a player's death. Elsewhere or
//! below: PVP loot (PlayerKillItem, corpse.rs), the graveyard timer, GM corpse commands (#corpse),
//! SummonAllCharacterCorpses and the corpse depop messages to other zones (`summon_all_corpses`),
//! Zone:LevelBasedEXPMods, the player event logs (`pe_rez`, `pe_death`).
//! Without a world link, consent and resurrection requests are applied in this zone directly
//! (the C++ sends them through world and gets them back).

use eq_db_repos::tables::character_corpse_items::CharacterCorpseItems;
use eq_db_repos::tables::character_corpses::CharacterCorpses;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::Resurrect_Struct;

use crate::Server;
use crate::db::Db;
use crate::death::Corpse;
use crate::inventory_profile::{InventoryProfile, invbag, invslot};
use crate::log;
use crate::loot::{Coin, LootItem};
use crate::pod;
use crate::rules::Rules;
use crate::servertalk::*;
use crate::structs::emu::NewSpawn_Struct;
use crate::timer::Timer;
use crate::worldserver::chat;

/// string_ids.h
pub const CORPSE_TOO_OLD: u32 = 231;
pub const CORPSE_TOO_FAR: u32 = 389;
pub const CONSENT_DENIED: u32 = 390;
pub const CONSENT_YOURSELF: u32 = 399;
pub const CONSENT_WAIT: u32 = 400;
pub const REZZ_ALREADY_PENDING: u32 = 1379;
pub const CORPSEDRAG_LIMIT: u32 = 4061;
pub const CORPSEDRAG_ALREADY: u32 = 4062;
pub const CORPSEDRAG_SOMEONE_ELSE: u32 = 4063;
pub const CORPSEDRAG_BEGIN: u32 = 4064;
pub const CORPSEDRAG_STOPALL: u32 = 4065;
pub const CORPSEDRAG_STOP: u32 = 4066;

/// Chat::SpellWornOff
const CHAT_SPELL_WORN_OFF: u32 = 284;

/// `KilledByTypes` (zone/common.h), stored in `character_corpses.killed_by`: a death without a killer
/// is `Killed_NPC`, the default of `Client::Death`
pub mod killed_by {
    pub const NPC: u8 = 0;
    pub const DUEL: u8 = 1;
    pub const PVP: u8 = 2;
}

/// EQ::consent
mod consent {
    pub const NORMAL: u8 = 0;
    pub const GROUP: u8 = 1;
    pub const RAID: u8 = 2;
}

/// What the death took from the character, written with the new corpse in one transaction (Corpse::Corpse(client):
/// TransactionBegin, the inventory rows, the coin, the corpse, TransactionCommit), so a crash leaves either the
/// character with everything or the corpse with it.
pub(crate) struct DeathSave {
    /// the inventory writes: the emptied slots, then the cursor queue
    pub inv: Vec<crate::inventory::InvOp>,
    /// platinum, gold, silver, copper, then the cursor's, as the character has them now
    pub coin: [i32; 8],
    /// the dying client's entity id and session: these writes are made only while it is in the zone (who
    /// comes back has read the tables again, and may get the same id)
    pub client: u16,
    pub session: std::sync::Arc<()>,
    /// when it died
    pub time: i64,
    /// the row id an earlier try reached COMMIT with (0: none): that try may have made the corpse
    pub row: std::sync::atomic::AtomicU32,
}

/// A queued new corpse: its row, its items and what the death took.
type NewCorpse = (CharacterCorpses, Vec<CharacterCorpseItems>, DeathSave);

/// How long zone stop waits, in all, for queued corpses: inside the exit's own limit.
const QUEUED_CORPSE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The row the queued job made (0: none), and the job's payload, which it holds until it is over.
pub(crate) type QueuedCorpse = (
    std::sync::Arc<std::sync::atomic::AtomicU32>,
    std::sync::Arc<NewCorpse>,
);

/// A character's corpses here whose rows lag behind them: entity ids, row ids, and the times of those
/// whose first save still waits.
#[derive(Default)]
pub(crate) struct LaggingCorpses {
    pub ids: Vec<u16>,
    pub rows: Vec<u32>,
    pub deaths: Vec<i64>,
}

/// platinum, gold, silver, copper, then the cursor's
fn purse(pp: &crate::structs::emu::PlayerProfile_Struct) -> [i32; 8] {
    [
        pp.platinum,
        pp.gold,
        pp.silver,
        pp.copper,
        pp.platinum_cursor,
        pp.gold_cursor,
        pp.silver_cursor,
        pp.copper_cursor,
    ]
}

/// What a player corpse is on top of the shared corpse state (the `m_is_player_corpse` half of
/// `Corpse`).
pub struct PlayerCorpseData {
    /// the new corpse's death save (save_player_corpse writes it with the corpse)
    pub(crate) death_save: Option<DeathSave>,
    pub character_id: u32,
    pub account_id: u32,
    /// m_corpse_db_id (character_corpses.id; 0 = not stored)
    pub db_id: u32,
    /// corpse_name: the owner's name
    pub owner: Vec<u8>,
    pub rezzable: bool,
    /// IsRezzed
    pub rezzed: bool,
    pub locked: bool,
    pub rezzed_exp: u32,
    pub gm_exp: u32,
    pub remaining_rez_time: u32,
    pub killed_by: u8,
    pub consent_names: Vec<String>,
    pub consent_guild: u32,
    pub consent_group: u32,
    pub consent_raid: u32,
    /// m_item_tint (the nine wc_ columns)
    pub tint: [u32; 9],
    pub entity_variables: String,
    /// m_corpse_rezzable_timer (disabled until SetRezTimer)
    pub rez_timer: Timer,
    pub check_rezzable_timer: Timer,
    pub check_owner_online_timer: Timer,
    /// m_corpse_graveyard_timer (`Zone:GraveyardTimeMS`; disabled without a graveyard)
    pub graveyard_timer: Timer,
    pub owner_online: bool,
    /// m_is_corpse_changed
    pub changed: bool,
    /// a resurrection was completed: `CompleteResurrection` ends with `Save()` (corpse.cpp:2036), which the next
    /// corpse pass does (the world message that completes it is not async)
    pub save_now: bool,
    /// the new corpse waits in the owner's save queue for the database: its row id, once written
    pub(crate) queued: Option<QueuedCorpse>,
    /// a save that found the database away is tried again
    pub(crate) retry: Timer,
    /// the saves in a row that the database has answered with an error (`save_later`)
    failed_saves: u32,
    /// the deletes of the emptied corpse that the database has not taken: it is deleted, never buried
    failed_deletes: u32,
    /// the item rows (slot, item) that looting this corpse has asked to delete
    pub(crate) looted: Vec<(i16, u32)>,
}

impl PlayerCorpseData {
    pub(crate) fn new(
        character_id: u32,
        account_id: u32,
        owner: Vec<u8>,
        owner_check_ms: u32,
    ) -> Self {
        PlayerCorpseData {
            death_save: None,
            character_id,
            account_id,
            db_id: 0,
            owner,
            rezzable: true,
            rezzed: false,
            locked: false,
            rezzed_exp: 0,
            gm_exp: 0,
            remaining_rez_time: 0,
            killed_by: killed_by::NPC,
            consent_names: vec![],
            consent_guild: 0,
            consent_group: 0,
            consent_raid: 0,
            tint: [0; 9],
            entity_variables: "{}".into(),
            rez_timer: Timer::disabled(),
            check_rezzable_timer: Timer::new(1000),
            check_owner_online_timer: Timer::new(owner_check_ms),
            graveyard_timer: Timer::disabled(),
            owner_online: false,
            changed: false,
            save_now: false,
            queued: None,
            retry: Timer::disabled(),
            failed_saves: 0,
            failed_deletes: 0,
            looted: vec![],
        }
    }

    /// A refused save is made again, each time after twice as long, six times, then every 10 minutes for as
    /// long as the zone runs, so a database that is repaired later still gets the corpse. True: the quick
    /// tries are over (say so once).
    pub(crate) fn save_later(&mut self) -> bool {
        self.failed_saves = self.failed_saves.saturating_add(1);
        self.retry.start(match self.failed_saves {
            n @ ..=6 => 10_000 << (n - 1),
            _ => 600_000,
        });
        self.failed_saves == 7
    }

    #[cfg(test)]
    pub(crate) fn for_test(character_id: u32, owner: &[u8]) -> Self {
        Self::new(character_id, 0, owner.to_vec(), 300_000)
    }

    /// Corpse::Summon's consent test: a listed name, or the guild/group/raid the owner consented
    pub fn is_consented(&self, name: &[u8], guild: u32, group: u32, raid: u32) -> bool {
        self.consent_names
            .iter()
            .any(|n| n.as_bytes().eq_ignore_ascii_case(name))
            || (self.consent_guild != 0
                && self.consent_guild != u32::MAX
                && guild == self.consent_guild)
            || (self.consent_group != 0 && group == self.consent_group)
            || (self.consent_raid != 0 && raid == self.consent_raid)
    }

    /// Corpse::AddConsentName
    pub fn add_consent_name(&mut self, name: &str) {
        if !self
            .consent_names
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
        {
            self.consent_names.push(name.to_string());
        }
    }

    /// Corpse::RemoveConsentName
    pub fn remove_consent_name(&mut self, name: &str) {
        self.consent_names.retain(|n| !n.eq_ignore_ascii_case(name));
    }

    /// Corpse::CompleteResurrection(timer_expired)
    pub fn complete_resurrection(&mut self, timer_expired: bool) {
        self.remaining_rez_time = self.rez_timer.remaining();
        if timer_expired {
            self.remaining_rez_time = 0;
            self.rezzable = false; // players can no longer rez this corpse
            self.rez_timer.disable();
        }
        self.rezzed = true;
        self.rezzed_exp = 0;
        self.changed = true;
    }

    /// Corpse::SetRezTimer (the owner's online state is already in `owner_online`)
    pub fn set_rez_timer(&mut self, duel_ms: u32, rez_ms: u32, initial: bool) {
        if !self.rezzable {
            self.rez_timer.disable();
            return;
        }
        if !self.owner_online && !initial {
            self.rez_timer.disable();
            return;
        }
        if self.rez_timer.enabled() && !initial {
            return;
        }
        if initial {
            self.remaining_rez_time = if self.killed_by == killed_by::DUEL {
                duel_ms
            } else {
                rez_ms
            };
        }
        if self.remaining_rez_time < 1 {
            self.complete_resurrection(true);
            return;
        }
        self.rez_timer.set_timer(self.remaining_rez_time);
    }
}

/// The experience Client::Death takes: the loss before the level, GM, PVP and `DeathKeepLevel`
/// rules apply to the player's experience (`exp`, with `exp_for_level` the experience the
/// current level starts at). 0 outside Character:DeathExpLossLevel..=DeathExpLossMaxLevel and
/// when a client (or its pet) killed the player.
pub fn death_exp_loss(
    level: u8,
    exp: u32,
    exp_for_level: u32,
    rules: &Rules,
    killed_by_client: bool,
    level_exp_mod: Option<f32>,
) -> i32 {
    let mut loss = if rules.b("Character:UseDeathExpLossMult") {
        const LOSSES: [f32; 11] = [
            0.005, 0.015, 0.025, 0.035, 0.045, 0.055, 0.065, 0.075, 0.085, 0.095, 0.110,
        ];
        let m = rules.i("Character:DeathExpLossMultiplier");
        let m = if (0..=10).contains(&m) { m as usize } else { 3 };
        (exp as f32 * LOSSES[m]) as i32
    } else {
        (f64::from(level) * (f64::from(level) / 18.0) * 12000.0) as i32
    };
    // Zone:LevelBasedEXPMods: the loss scales with the level's ExpMod (a level with no entry
    // reads 0: kept C++ quirk, `level_exp_mod[GetLevel()]` default-constructs a zero entry)
    if let Some(m) = level_exp_mod {
        loss = (loss as f32 * m) as i32;
    }
    if loss > 0 && rules.b("Character:DeathKeepLevel") {
        let level_exp = (exp as i32).wrapping_sub(exp_for_level as i32);
        if loss > level_exp {
            loss = level_exp;
        }
    }
    if i32::from(level) < rules.i("Character:DeathExpLossLevel")
        || i32::from(level) > rules.i("Character:DeathExpLossMaxLevel")
        || killed_by_client
    {
        return 0;
    }
    loss
}

/// The experience a resurrection spell with `base` percent restores from the `pending` on the
/// corpse (Client::OPRezzAnswer): a spell under 100% scales it (the C++ divides the integer by
/// 100 before multiplying), 100% restores all of it.
pub fn rez_exp_restore(pending: i32, base: i32) -> i32 {
    if pending > 0 && base > 0 && base < 100 {
        pending / 100 * base
    } else if base == 100 && pending > 0 {
        pending
    } else {
        0
    }
}

/// A `LootItem` for what a client holds in `inst` (Corpse::MoveItemToCorpse -> AddItem).
fn loot_item_of(inst: &crate::item_instance::ItemInstance, slot: i16) -> LootItem {
    let mut li = LootItem::new(inst.id());
    li.equip_slot = slot;
    li.charges = inst.charges as u16;
    li.augs = inst.augment_ids();
    li.attuned = inst.attuned;
    li.custom_data = inst.custom_data_string();
    li.ornament_icon = inst.ornament_icon;
    li.ornament_idfile = inst.ornament_idfile;
    li.ornament_hero_model = inst.ornament_hero_model;
    li
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Corpse::CalcCorpseName for a player: RemoveNumbers(name) + "'s corpse" + id, 63 characters
fn corpse_entity_name(owner: &[u8], id: u16) -> Vec<u8> {
    let mut tail = format!("'s corpse{id}").into_bytes();
    let mut name = crate::npc::remove_numbers(owner);
    name.truncate(63usize.saturating_sub(tail.len()));
    name.append(&mut tail);
    name
}

/// What `Mob::FillSpawnStruct` of a player's `Corpse` gives before its race, looks and worn items (`Corpse::FillSpawnStruct`,
/// corpse.cpp:1804). Nothing comes from the player's own spawn: no GM, anonymous or AFK flag, title, surname or speed.
fn player_corpse_spawn_struct() -> NewSpawn_Struct {
    let mut spawn: NewSpawn_Struct = pod::zeroed();
    let s = &mut spawn.spawn;
    s.NPC = 2;
    s.max_hp = 120;
    s.bodytype = 1; // BodyType::Humanoid
    s.guildrank = 0xFF;
    s.set_to_0xFF = [0xFF; 8];
    s.mount_color = 0xFF;
    s.StandState = crate::client::ANIM_STAND;
    s.targetable_with_hotkey = 1;
    s.untargetable = 1; // `IsTargetable()`: without it the client cannot target the corpse
    s.flymode = crate::npc::GRAVITY_WATER as u8; // the `Mob` constructor's GravityBehavior::Water
    spawn
}

fn set_spawn_position(c: &mut Corpse) {
    use crate::client::{float_to_eq12, float_to_eq19};
    let s = &mut c.spawn.spawn;
    s.set_heading(float_to_eq12(c.position[3]));
    s.set_x(float_to_eq19(c.position[0]));
    s.set_y(float_to_eq19(c.position[1]));
    s.set_z(float_to_eq19(c.position[2]));
}

/// Mob::GetHerosForgeModel of a corpse: the worn item's model in the armor slots and the primary, a short model
/// id (1..=999) made the slot's own (model * 100 + slot)
fn corpse_heros_forge_model(item: &crate::item_data::ItemData, material_slot: u8) -> u32 {
    if material_slot > 7 {
        return 0;
    }
    let h = item.HerosForgeModel;
    if (1..=999).contains(&h) {
        h * 100 + u32::from(material_slot)
    } else {
        h
    }
}

/// `Corpse::GetEquipmentColor`: the saved tint where its UseTint byte is set, else the item's colour; 0
/// without an item.
fn corpse_equipment_color(tint: u32, item: Option<&crate::item_data::ItemData>) -> u32 {
    item.map_or(0, |it| if tint >> 24 != 0 { tint } else { it.Color })
}

impl Server {
    /// Corpse::Corpse(Client*, rez_exp, killed_by): the corpse of client `id`, taking what the
    /// C++ moves off the player (coin unless RespawnFromHover, every possession and bag content)
    /// and removing it from the inventory (and the inventory table). `corpse_id` is the entity id
    /// the corpse will have (the dead player's old id). None when the client is gone. The corpse
    /// is not stored or added to the zone yet.
    pub(crate) async fn make_player_corpse(
        &mut self,
        id: u16,
        corpse_id: u16,
        rez_exp: i32,
        killed_by: u8,
    ) -> Option<Corpse> {
        let from_hover = self.rules.b("Character:RespawnFromHover");
        let leave_cursor_money = self.rules.b("Character:LeaveCursorMoneyOnCorpse");
        let decay = self.rules.i("Character:CorpseDecayTime").max(1) as u32;
        let (duel, res) = (
            self.rules.i("Character:DuelCorpseResTime").max(0) as u32,
            self.rules.i("Character:CorpseResTime").max(0) as u32,
        );
        let owner_check = self.rules.i("Character:CorpseOwnerOnlineCheckTime").max(0) as u32 * 1000;
        let unlock = self.rules.i("NPC:CorpseUnlockTimer").max(0) as u32;
        let take_things = (!self.rules.b("Character:LeaveNakedCorpses")
            || self.rules.b("Character:LeaveCorpses"))
            && i32::from(self.entity.clients.get(&id)?.level)
                >= self.rules.i("Character:DeathItemLossLevel");
        let group = {
            let c = self.entity.clients.get(&id)?;
            self.groups
                .get_group_by_client_name(&String::from_utf8_lossy(&c.name))
                .map_or(0, |g| g.id)
        };
        let c = self.entity.clients.get_mut(&id)?;
        let mut spawn = player_corpse_spawn_struct();
        {
            let s = &mut spawn.spawn;
            s.race = c.race as u32;
            s.gender = c.gender;
            s.class_ = c.class_;
            s.deity = c.deity as u16;
            s.level = c.level;
            // `Corpse::Corpse(Client*)` takes `c->GetSize()` (corpse.cpp:205): the race's size
            s.size = c.size;
            s.haircolor = c.pp.haircolor;
            s.beardcolor = c.pp.beardcolor;
            s.eyecolor1 = c.pp.eyecolor1;
            s.eyecolor2 = c.pp.eyecolor2;
            s.hairstyle = c.pp.hairstyle;
            s.face = c.pp.face;
            s.beard = c.pp.beard;
            s.drakkin_heritage = c.pp.drakkin_heritage;
            s.drakkin_tattoo = c.pp.drakkin_tattoo;
            s.drakkin_details = c.pp.drakkin_details;
        }
        let owner = c.name.clone();
        let mut loot = crate::corpse::CorpseLoot::empty(c.level, unlock);
        (loot.race, loot.gender, loot.size) = (c.race, c.gender, c.size);
        // a Client's texture and helm texture are 0xFF
        (loot.texture, loot.helmtexture) = (0xFF, 0xFF);
        let mut p = PlayerCorpseData::new(c.character_id, c.account_id, owner.clone(), owner_check);
        p.changed = true;
        if self.zone.as_ref().is_some_and(|z| z.graveyard_id != 0.0) {
            p.graveyard_timer = Timer::new(self.rules.i("Zone:GraveyardTimeMS").max(1) as u32);
        }
        p.owner_online = true;
        p.rezzed_exp = rez_exp.max(0) as u32;
        p.killed_by = killed_by;
        p.consent_guild = if c.pp.guildAutoconsent != 0 {
            c.guild_id
        } else {
            0
        };
        p.consent_group = if c.pp.groupAutoconsent != 0 { group } else { 0 };
        let mut removed: Vec<i16> = vec![];
        if take_things {
            // the C++ keeps the coin on a SoF+ client that respawns from hover
            if !from_hover {
                loot.coin = Coin {
                    copper: c.pp.copper.max(0) as u32,
                    silver: c.pp.silver.max(0) as u32,
                    gold: c.pp.gold.max(0) as u32,
                    platinum: c.pp.platinum.max(0) as u32,
                };
                c.pp.copper = 0;
                c.pp.silver = 0;
                c.pp.gold = 0;
                c.pp.platinum = 0;
                if leave_cursor_money {
                    loot.coin.copper += c.pp.copper_cursor.max(0) as u32;
                    loot.coin.silver += c.pp.silver_cursor.max(0) as u32;
                    loot.coin.gold += c.pp.gold_cursor.max(0) as u32;
                    loot.coin.platinum += c.pp.platinum_cursor.max(0) as u32;
                    c.pp.copper_cursor = 0;
                    c.pp.silver_cursor = 0;
                    c.pp.gold_cursor = 0;
                    c.pp.platinum_cursor = 0;
                }
            }
            let tints = c.pp.item_tint.Slot;
            for (i, t) in tints.iter().enumerate() {
                p.tint[i] = t.Color;
            }
            for slot in invslot::POSSESSIONS_BEGIN..=invslot::POSSESSIONS_END {
                let Some(inst) = c.items.inv.get(slot) else {
                    continue;
                };
                loot.items.push(loot_item_of(inst, slot));
                removed.push(slot);
                // what the client is told goes in C++'s order: the bag's contents, then the bag
                let mut gone: Vec<i16> = vec![];
                if inst.is_class_bag()
                    && (invslot::GENERAL_BEGIN..=invslot::slotCursor).contains(&slot)
                {
                    for sub in invbag::SLOT_BEGIN..=invbag::SLOT_END {
                        let real = InventoryProfile::calc_slot_id2(slot, sub as u8);
                        if let Some(b) = c.items.inv.get(real) {
                            loot.items.push(loot_item_of(b, real));
                            removed.push(real);
                            gone.push(real);
                        }
                    }
                }
                gone.push(slot);
                // DeleteItemInInventory: a bag goes with its contents
                c.items.inv.pop_item(slot);
                // corpse.cpp:467, 471 `DeleteItemInInventory(slot, 0, true, false)`: nothing is left in the slot, so
                // inventory.cpp:1022 tells the client with an OP_MoveItem from the slot to nowhere
                for s in gone {
                    let packet = crate::inventory::MoveItem {
                        from_slot: i32::from(s) as u32,
                        to_slot: 0xFFFF_FFFF,
                        number_in_stack: 0xFFFF_FFFF,
                    };
                    c.queue(OP_MoveItem, packet.bytes());
                }
            }
        }
        let name = corpse_entity_name(&owner, corpse_id);
        pod::strcpy(&mut spawn.spawn.name, &name);
        spawn.spawn.spawnId = u32::from(corpse_id);
        let mut corpse = Corpse {
            position: c.position,
            spawn,
            decay: Timer::new(decay),
            loot,
            player: Some(p),
        };
        set_spawn_position(&mut corpse);
        self.fill_corpse_equipment(&mut corpse);
        if let Some(p) = corpse.player.as_mut() {
            p.set_rez_timer(duel, res, true);
        }
        // the inventory table: the removed slots, then the cursor queue, written with the corpse
        // (save_player_corpse) in one transaction, as upstream
        if let Some(c) = self.entity.clients.get(&id) {
            if c.items.loaded {
                let mut inv: Vec<crate::inventory::InvOp> = removed
                    .iter()
                    .map(|&s| crate::inventory::InvOp::Slot(s, None))
                    .collect();
                inv.push(crate::inventory::InvOp::Cursor(c.items.inv.cursor.clone()));
                if let Some(p) = corpse.player.as_mut() {
                    p.death_save = Some(DeathSave {
                        inv,
                        coin: purse(&c.pp),
                        client: id,
                        session: c.session.clone(),
                        time: now_secs(),
                        row: Default::default(),
                    });
                }
            } else {
                log!(
                    Error,
                    "Inventory of [{}] was not loaded: save skipped",
                    String::from_utf8_lossy(&c.name)
                );
            }
        }
        Some(corpse)
    }

    /// The materials a corpse shows: what its worn items look like
    pub(crate) fn fill_corpse_equipment(&mut self, corpse: &mut Corpse) {
        let tint = corpse.player.as_ref().map_or([0; 9], |p| p.tint);
        for m in 0..9u8 {
            // Corpse::GetEquippedItemFromTextureSlot
            let slot = InventoryProfile::calc_slot_from_material(m);
            let item = corpse
                .loot
                .items
                .iter()
                .find(|i| i.equip_slot == slot)
                .and_then(|i| self.get_item(i.item_id));
            let s = &mut corpse.spawn.spawn;
            if let Some(item) = &item {
                // Mob::GetEquipmentMaterial (the weapon IDFile number) and Mob::GetHerosForgeModel
                s.equipment.Slot[m as usize].Material =
                    crate::npc::item_slot_material(item, m) as _;
                s.equipment.Slot[m as usize].HerosForgeModel = corpse_heros_forge_model(item, m);
                // Mob::IsEliteMaterialItem
                s.equipment.Slot[m as usize].EliteModel = item.EliteMaterial;
            }
            s.equipment_tint.Slot[m as usize].Color =
                corpse_equipment_color(tint[m as usize], item.as_deref());
        }
        // Corpse::UpdateEquipmentLight: the brightest worn item (not the ammo), or a lit common item carried
        let (mut light, mut general) = (0u8, 0u8);
        for i in &corpse.loot.items {
            let Some(item) = self.get_item(i.item_id) else {
                continue;
            };
            let l = item.Light as u8;
            if (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&i.equip_slot)
                && i.equip_slot != invslot::slotAmmo
            {
                if crate::inventory_profile::light_level_greater(l, light) {
                    light = l;
                }
            } else if (invslot::GENERAL_BEGIN..=invslot::GENERAL_END).contains(&i.equip_slot)
                && item.ItemClass == 0
                && (9..=13).contains(&l)
                && crate::inventory_profile::light_type_to_level(l) != 0
            {
                general = l;
            }
        }
        if crate::inventory_profile::light_level_greater(general, light) {
            light = general;
        }
        corpse.spawn.spawn.light = light;
    }

    /// Corpse::RemoveItem's SendWearChange: the item that was in `equip_slot` is gone, so everybody sees
    /// the corpse's slot as what is left there (nothing: material 0, no colour). A corpse has no texture
    /// profile; the hero's forge model is the item's (Mob::GetHerosForgeModel).
    pub(crate) fn corpse_slot_wear_change(&mut self, corpse: u16, equip_slot: i16) {
        let m = InventoryProfile::calc_material_from_slot(equip_slot);
        if m > 8 {
            return;
        }
        let Some(cp) = self.entity.corpses.get(&corpse) else {
            return;
        };
        let tint = cp.player.as_ref().map(|p| p.tint[usize::from(m)]);
        let item = cp
            .loot
            .items
            .iter()
            .find(|i| i.equip_slot == equip_slot)
            .and_then(|i| self.get_item(i.item_id));
        let mut w: eq_rof2::structs::emu::WearChange_Struct = eq_rof2::pod::zeroed();
        w.spawn_id = corpse;
        w.wear_slot_id = m;
        if let Some(item) = &item {
            w.material = crate::npc::item_slot_material(item, m);
            w.hero_forge_model = corpse_heros_forge_model(item, m);
            w.color.Color = corpse_equipment_color(tint.unwrap_or(0), Some(item.as_ref()));
        }
        if let Some(cp) = self.entity.corpses.get_mut(&corpse) {
            cp.spawn.spawn.equipment.Slot[usize::from(m)].Material = w.material as _;
            cp.spawn.spawn.equipment.Slot[usize::from(m)].HerosForgeModel = w.hero_forge_model;
        }
        self.entity.queue_clients(
            None,
            false,
            eq_rof2::ops::OP_WearChange,
            eq_rof2::pod::bytes(&w),
        );
    }

    /// The `character_corpses` row (with the look the spawn carries) and item rows of a corpse
    fn corpse_rows(
        corpse: &Corpse,
        zone_id: u32,
        instance_id: u16,
    ) -> Option<(CharacterCorpses, Vec<CharacterCorpseItems>)> {
        let p = corpse.player.as_ref()?;
        let s = &corpse.spawn.spawn;
        let (size, race, gender, class, deity, level) =
            (s.size, s.race, s.gender, s.class_, s.deity, s.level);
        let row = CharacterCorpses {
            id: p.db_id,
            charid: p.character_id,
            charname: String::from_utf8_lossy(&p.owner).into_owned(),
            zone_id: zone_id as i16,
            instance_id,
            x: corpse.position[0],
            y: corpse.position[1],
            z: corpse.position[2],
            heading: corpse.position[3],
            time_of_death: now_secs(),
            guild_consent_id: p.consent_guild,
            is_rezzed: u8::from(p.rezzed),
            is_buried: 0,
            was_at_graveyard: 0,
            is_locked: i8::from(p.locked),
            exp: p.rezzed_exp,
            size: size as u32,
            level: u32::from(level),
            race,
            gender: u32::from(gender),
            class_: u32::from(class),
            deity: u32::from(deity),
            texture: 0xFF,
            helm_texture: 0xFF,
            copper: corpse.loot.coin.copper,
            silver: corpse.loot.coin.silver,
            gold: corpse.loot.coin.gold,
            platinum: corpse.loot.coin.platinum,
            hair_color: u32::from(s.haircolor),
            beard_color: u32::from(s.beardcolor),
            eye_color_1: u32::from(s.eyecolor1),
            eye_color_2: u32::from(s.eyecolor2),
            hair_style: u32::from(s.hairstyle),
            face: u32::from(s.face),
            beard: u32::from(s.beard),
            drakkin_heritage: s.drakkin_heritage,
            drakkin_tattoo: s.drakkin_tattoo,
            drakkin_details: s.drakkin_details,
            wc_1: p.tint[0],
            wc_2: p.tint[1],
            wc_3: p.tint[2],
            wc_4: p.tint[3],
            wc_5: p.tint[4],
            wc_6: p.tint[5],
            wc_7: p.tint[6],
            wc_8: p.tint[7],
            wc_9: p.tint[8],
            rez_time: p.remaining_rez_time,
            gm_exp: p.gm_exp,
            killed_by: u32::from(p.killed_by),
            rezzable: u8::from(p.rezzable),
            entity_variables: p.entity_variables.clone(),
        };
        let items = corpse
            .loot
            .items
            .iter()
            .map(|i| CharacterCorpseItems {
                corpse_id: p.db_id,
                equip_slot: i.equip_slot as u32,
                item_id: i.item_id,
                charges: u32::from(i.charges),
                aug_1: i.augs[0],
                aug_2: i.augs[1],
                aug_3: i.augs[2],
                aug_4: i.augs[3],
                aug_5: i.augs[4],
                aug_6: i.augs[5] as i32,
                attuned: i16::from(i.attuned),
                custom_data: i.custom_data.clone(),
                ornamenticon: i.ornament_icon,
                ornamentidfile: i.ornament_idfile,
                ornament_hero_model: i.ornament_hero_model,
            })
            .collect();
        Some((row, items))
    }

    /// Corpse::Save: SaveCharacterCorpse (a new row and its items) or UpdateCharacterCorpse (the
    /// row only; items go away one by one through `delete_corpse_item_row`)
    pub(crate) async fn save_player_corpse(&mut self, id: u16) {
        let Some(z) = self
            .zone
            .as_ref()
            .map(|z| (z.zone_id, z.instance_id as u16))
        else {
            return;
        };
        // nothing to update before the queued row is there
        if !self.settle_new_corpse(id).await {
            return;
        }
        let Some(c) = self.entity.corpses.get(&id) else {
            return;
        };
        if !c.player.as_ref().is_some_and(|p| p.changed) {
            return;
        }
        let owner_character = c.player.as_ref().map_or(0, |p| p.character_id);
        let Some((row, items)) = Self::corpse_rows(c, z.0, z.1) else {
            return;
        };
        let death_save = self
            .entity
            .corpses
            .get_mut(&id)
            .and_then(|c| c.player.as_mut())
            .and_then(|p| p.death_save.take());
        // a new corpse's first save: what the death took from the character goes in one transaction with
        // the corpse rows, so a crash leaves the items and coin on exactly one of them
        if row.id == 0
            && let Some(mut death) = death_save
        {
            if !self.death_as_it_stands(owner_character, &mut death) {
                // shortcut: an owner who left before the corpse could be written keeps their rows. Coin
                // still on the corpse (they left while the write waited) is only in this line.
                log!(
                    Error,
                    "Corpse of character [{owner_character}] is not saved and its owner has left: it stays locked. Its coin: {:?}",
                    self.entity.corpses.get(&id).map(|c| c.loot.coin)
                );
                if let Some(p) = self
                    .entity
                    .corpses
                    .get_mut(&id)
                    .and_then(|c| c.player.as_mut())
                {
                    (p.death_save, p.changed) = (Some(death), false);
                }
                return;
            }
            let row = CharacterCorpses {
                time_of_death: death.time,
                ..row
            };
            Box::pin(self.queue_new_corpse(id, owner_character, row, items, death)).await;
            return;
        }
        // the owner's earlier queued saves land first
        let written = self.writer.flush(owner_character).await;
        let db = self.db.clone();
        let conn = match written {
            Ok(()) => db.conn().await.map_err(|e| e.to_string()),
            Err(_) => Err("the owner's queued saves are not written".to_string()),
        };
        let mut conn = match conn {
            Ok(c) => c,
            Err(e) => {
                log!(Error, "MySQL connection failed (corpse save): {e}");
                if let Some(p) = self
                    .entity
                    .corpses
                    .get_mut(&id)
                    .and_then(|c| c.player.as_mut())
                {
                    p.retry.start(2000);
                }
                return;
            }
        };
        let corpses = db.repo::<CharacterCorpses>();
        // false: the database did not take the update
        let mut stored = true;
        let new_id = if row.id == 0 {
            // ZoneDatabase::SaveCharacterCorpse inserts a NewEntity with the entry's fields but not its entity variables
            // (zonedb.cpp:3730-3790): the column stays empty until the next Corpse::Save writes "{}" or the variables
            let row = CharacterCorpses {
                entity_variables: String::new(),
                ..row
            };
            let r = crate::db::ok(
                corpses.insert_one(&mut conn, row).await,
                "SaveCharacterCorpse",
            );
            if r.id == 0 {
                return;
            }
            let mut items = items;
            for i in &mut items {
                i.corpse_id = r.id;
            }
            if !items.is_empty() {
                crate::db::ok(
                    db.repo::<CharacterCorpseItems>()
                        .replace_many(&mut conn, &items)
                        .await,
                    "SaveCharacterCorpse items",
                );
            }
            r.id
        } else {
            // UpdateCharacterCorpse changes the columns it lists and keeps the rest
            let id = row.id;
            let updated: crate::db::R<()> = async {
                let old = corpses.find_one(&mut conn, id).await?;
                if old.id != 0 {
                    let e = CharacterCorpses {
                        time_of_death: old.time_of_death,
                        is_rezzed: old.is_rezzed,
                        is_buried: old.is_buried,
                        was_at_graveyard: old.was_at_graveyard,
                        rezzable: old.rezzable,
                        rez_time: old.rez_time,
                        killed_by: old.killed_by,
                        gm_exp: old.gm_exp,
                        entity_variables: old.entity_variables,
                        ..row
                    };
                    corpses.update_one(&mut conn, &e).await?;
                }
                Ok(())
            }
            .await;
            stored = crate::db::ok(updated.map(Some), "UpdateCharacterCorpse").is_some();
            id
        };
        if let Some(p) = self
            .entity
            .corpses
            .get_mut(&id)
            .and_then(|c| c.player.as_mut())
        {
            p.db_id = new_id;
            if stored {
                (p.changed, p.failed_saves) = (false, 0);
            } else if p.save_later() {
                self.log_unsaved_corpse(id);
            }
        }
    }

    /// A new corpse's first save, as a job of the owner's save queue: whatever the owner picks up from
    /// here on is written after it, also when it waits for the database.
    async fn queue_new_corpse(
        &mut self,
        id: u16,
        owner: u32,
        row: CharacterCorpses,
        items: Vec<CharacterCorpseItems>,
        death: DeathSave,
    ) {
        let made = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let job = std::sync::Arc::new((row, items, death));
        let (rows, row_id) = (job.clone(), made.clone());
        self.writer
            .submit(owner, move |db| {
                let (rows, row_id) = (rows.clone(), row_id.clone());
                async move {
                    let r = write_new_corpse(&db, owner, &rows.0, &rows.1, &rows.2).await;
                    if let Some(new) = crate::db::ok(r.map(Some), "SaveCharacterCorpse") {
                        row_id.store(new, std::sync::atomic::Ordering::SeqCst);
                    }
                }
            })
            .await;
        if let Some(p) = self
            .entity
            .corpses
            .get_mut(&id)
            .and_then(|c| c.player.as_mut())
        {
            (p.queued, p.changed) = (Some((made, job)), false);
        }
        let _ = self.writer.wait_at(owner, "new corpse").await;
        self.settle_new_corpse(id).await;
    }

    /// The queued new corpse once its job is over: the row it made, or, when it wrote nothing (refused,
    /// given up), the death save back for the next corpse save. False: the job still waits.
    async fn settle_new_corpse(&mut self, id: u16) -> bool {
        let Some(p) = self
            .entity
            .corpses
            .get_mut(&id)
            .and_then(|c| c.player.as_mut())
        else {
            return true;
        };
        let Some((made, job)) = p.queued.take() else {
            return true;
        };
        match std::sync::Arc::try_unwrap(job) {
            Err(job) => {
                p.queued = Some((made, job));
                return false;
            }
            Ok((_, _, death)) => match made.load(std::sync::atomic::Ordering::SeqCst) {
                0 => {
                    (p.death_save, p.changed) = (Some(death), true);
                    let gave_up = p.save_later();
                    self.give_death_coin_back(id).await;
                    if gave_up {
                        self.log_unsaved_corpse(id);
                    }
                    return false;
                }
                new => (p.db_id, p.failed_saves) = (new, 0),
            },
        }
        true
    }

    /// A last try for the corpses whose save was refused: they go with the zone. A depopped one with no
    /// row stays gone, as in the corpse pass: saved, a buried corpse would be there twice.
    pub(crate) async fn save_unsaved_corpses(&mut self) {
        // a queued job that then writes nothing would go with the zone, and the coin with it: the purse
        // saved behind it is empty
        // shortcut: a job still queued after this and refused later loses the coin; put the last try in the
        // queue if queues get that slow
        let until = tokio::time::Instant::now() + QUEUED_CORPSE_WAIT;
        let queued: Vec<(u16, u32)> = self
            .entity
            .corpses
            .iter()
            .filter_map(|(&id, c)| {
                let p = c.player.as_ref()?;
                p.queued.as_ref().map(|_| (id, p.character_id))
            })
            .collect();
        for (id, owner) in queued {
            let wait = self.writer.hold_at(owner, "corpse at zone stop");
            let _ = tokio::time::timeout_at(until, wait).await;
            self.settle_new_corpse(id).await;
        }
        let unsaved: Vec<u16> = self
            .entity
            .corpses
            .iter()
            .filter(|(_, c)| {
                let depop = c.loot.depop;
                c.player
                    .as_ref()
                    .is_some_and(|p| p.changed && (!depop || p.db_id != 0))
            })
            .map(|(&id, _)| id)
            .collect();
        for id in unsaved {
            self.save_player_corpse(id).await;
        }
    }

    /// `EntityList::RemoveAllCorpsesByCharID` saves before a summon reads the rows. Returns the character's
    /// corpses here whose rows still lag behind them: brought up from those, what was looted would be back.
    pub(crate) async fn save_corpses_before_summon(&mut self, char_id: u32) -> LaggingCorpses {
        // queued death saves first; one that is not over by then is told by its time below
        let _ = self.writer.wait_at(char_id, "corpse summon").await;
        let local: Vec<(u16, u16)> = self
            .entity
            .corpses
            .iter()
            .filter_map(|(&id, c)| {
                let p = c.player.as_ref()?;
                // deleted: saved again it would be a new row
                let gone = c.loot.depop && p.db_id == 0;
                let looter = c.loot.being_looted_by.or(c.loot.last_looter);
                (p.character_id == char_id && !gone).then_some((id, looter.unwrap_or(0)))
            })
            .collect();
        let mut lagging = LaggingCorpses::default();
        for (id, looter) in local {
            let looted_rows = self.corpse_keeps_items(looter, id).await;
            self.save_player_corpse(id).await;
            let Some(p) = self.entity.corpses.get(&id).and_then(|c| c.player.as_ref()) else {
                continue;
            };
            if !(looted_rows || p.changed || p.queued.is_some()) {
                continue;
            }
            lagging.ids.push(id);
            let death_row = p
                .death_save
                .as_ref()
                .map_or(0, |d| d.row.load(std::sync::atomic::Ordering::SeqCst));
            lagging.rows.push(p.db_id.max(death_row));
            lagging
                .deaths
                .extend(p.queued.as_ref().map(|(_, job)| job.2.time));
        }
        lagging
    }

    /// What a corpse whose save keeps being refused holds, for whoever has to restore it
    fn log_unsaved_corpse(&self, id: u16) {
        let Some(c) = self.entity.corpses.get(&id) else {
            return;
        };
        let items: Vec<u32> = c.loot.items.iter().map(|i| i.item_id).collect();
        log!(
            Error,
            "Corpse of character [{}] is still not saved after 7 tries, now tried every 10 minutes while the zone runs. Coin: {:?}, items: {items:?}",
            c.player.as_ref().map_or(0, |p| p.character_id),
            c.loot.coin
        );
    }

    /// A death save that wrote nothing left the coin in the owner's row, but the dying session's purse is
    /// empty and its next save would write that: the coin goes back from the corpse to that purse.
    async fn give_death_coin_back(&mut self, id: u16) {
        let Some(c) = self.entity.corpses.get_mut(&id) else {
            return;
        };
        let Some(p) = c.player.as_ref() else { return };
        let Some(death) = p.death_save.as_ref() else {
            return;
        };
        // a COMMIT whose reply was lost may have left the coin on a stored corpse
        if death.row.load(std::sync::atomic::Ordering::SeqCst) != 0
            || !self.entity.clients.get(&death.client).is_some_and(|cl| {
                cl.character_id == p.character_id
                    && std::sync::Arc::ptr_eq(&cl.session, &death.session)
            })
        {
            return;
        }
        let (client, coin) = (death.client, std::mem::take(&mut c.loot.coin));
        self.add_money_to_pp(client, coin).await;
    }

    /// The death save as the dying client has those slots and coin now, so that making it late does not
    /// delete what they have picked up since. False: that session is gone, and their rows are not ours.
    fn death_as_it_stands(&self, owner: u32, death: &mut DeathSave) -> bool {
        let Some(c) = self.entity.clients.get(&death.client).filter(|c| {
            c.character_id == owner && std::sync::Arc::ptr_eq(&c.session, &death.session)
        }) else {
            return false;
        };
        crate::inventory::as_it_stands(&mut death.inv, &c.items.inv);
        death.coin = purse(&c.pp);
        true
    }

    /// Whether the emptied corpse still has a row of an item that was looted from it: the looter's save is
    /// not written (yet). A row that a script left (`RemoveItemByID`) goes with the corpse, as upstream.
    pub(crate) async fn corpse_keeps_items(&mut self, looter: u16, id: u16) -> bool {
        let (db_id, looted) = self
            .entity
            .corpses
            .get(&id)
            .and_then(|c| c.player.as_ref())
            .map_or((0, vec![]), |p| (p.db_id, p.looted.clone()));
        let cid = self.cl(looter).map(|c| c.character_id);
        if db_id == 0 || looted.is_empty() {
            return false;
        }
        // the looter's saves and the deletes behind them; what did not finish is still a row
        if let Some(cid) = cid
            && self.writer.wait_at(cid, "looted corpse").await.is_err()
        {
            return true;
        }
        let Ok(mut conn) = self.db.conn().await else {
            return true;
        };
        let rows = self
            .db
            .repo::<CharacterCorpseItems>()
            .count(
                &mut conn,
                &format!(
                    "`corpse_id` = {db_id} AND ({})",
                    looted
                        .iter()
                        .map(|(s, i)| format!("(`equip_slot` = {s} AND `item_id` = {i})"))
                        .collect::<Vec<_>>()
                        .join(" OR ")
                ),
            )
            .await;
        !matches!(rows, Ok(0))
    }

    /// Corpse::Delete: the rows go, and the next Process removes the corpse. A row that cannot be deleted
    /// keeps its `db_id`; an emptied corpse also stays, without its coin and items in the row, and its
    /// decay deletes it later (six times, then the row stays, empty of coin).
    pub(crate) async fn delete_player_corpse(&mut self, id: u16) {
        let Some(c) = self.entity.corpses.get_mut(&id) else {
            return;
        };
        c.loot.depop = true;
        let Some(db_id) = c.player.as_ref().map(|p| p.db_id) else {
            return;
        };
        if db_id == 0 {
            return;
        }
        let db = self.db.clone();
        let mut gone = false;
        if let Ok(mut conn) = db.conn().await {
            let r = db
                .repo::<CharacterCorpses>()
                .delete_one(&mut conn, db_id)
                .await;
            gone = crate::db::ok(r.map(Some), "DeleteCharacterCorpse").is_some();
            if gone {
                crate::db::ok(
                    db.repo::<CharacterCorpseItems>()
                        .delete_where(&mut conn, &format!("`corpse_id` = {db_id}"))
                        .await,
                    "DeleteCharacterCorpse items",
                );
            }
        }
        let Some(c) = self.entity.corpses.get_mut(&id) else {
            return;
        };
        let Some(p) = c.player.as_mut() else { return };
        if gone {
            p.db_id = 0;
        } else if c.loot.is_empty() {
            // the row still has what was looted: the next pass writes it empty
            c.loot.depop = false;
            (p.changed, p.save_now) = (true, true);
            p.failed_deletes += 1;
            if p.failed_deletes <= 6 {
                c.decay.start(10_000 << (p.failed_deletes - 1));
            } else {
                c.decay.disable();
                log!(
                    Error,
                    "Emptied corpse [{db_id}] cannot be deleted: its row stays"
                );
            }
        }
    }

    /// ZoneDatabase::BuryCharacterCorpse: true when it worked
    async fn bury_player_corpse(&mut self, db_id: u32) -> bool {
        let db = self.db.clone();
        let Ok(mut conn) = db.conn().await else {
            return false;
        };
        crate::db::ok(
            db.repo::<CharacterCorpses>()
                .bury_corpse(&mut conn, db_id)
                .await,
            "BuryCharacterCorpse",
        ) > 0
    }

    /// QuestManager::buryplayercorpse after the row was buried: the corpse in this zone is saved and
    /// depopped (Save, DepopPlayerCorpse); otherwise the character's client in this zone sends
    /// ServerOP_DepopPlayerCorpse (Client::DepopPlayerCorpse). Upstream calls that on a null client
    /// when the character is not in the zone either; here nothing is sent then.
    pub(crate) async fn quest_depop_buried_corpse(&mut self, char_id: u32, corpse_id: u32) {
        let here = self
            .entity
            .corpses
            .iter()
            .find(|(_, c)| c.player.as_ref().is_some_and(|p| p.db_id == corpse_id))
            .map(|(&id, _)| id);
        if let Some(id) = here {
            self.save_player_corpse(id).await;
            if let Some(c) = self.entity.corpses.get_mut(&id) {
                c.loot.depop = true;
            }
            return;
        }
        if !self
            .entity
            .clients
            .values()
            .any(|c| c.character_id == char_id)
        {
            return;
        }
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        // ServerDepopPlayerCorpse_Struct: DBID, ZoneID, InstanceID (12 bytes with padding)
        let mut b = corpse_id.to_le_bytes().to_vec();
        b.extend(zone_id.to_le_bytes());
        b.extend((instance_id as u16).to_le_bytes());
        b.extend([0u8; 2]);
        self.world.send(OP_DEPOP_PLAYER_CORPSE, &b);
    }

    /// ZoneDatabase::SummonBuriedCharacterCorpses: the character's oldest buried corpse comes to
    /// the position with a fresh `Character:CorpseDecayTime` decay, is spawned, and its row is
    /// unburied into this zone.
    pub(crate) async fn quest_summon_buried_corpse(&mut self, char_id: u32, pos: [f32; 4]) {
        let Some((zone_id, instance_id)) = self.zone.as_ref().map(|z| (z.zone_id, z.instance_id))
        else {
            return;
        };
        let db = self.db.clone();
        let Ok(mut conn) = db.conn().await else {
            return;
        };
        let rows = crate::db::ok(
            db.repo::<CharacterCorpses>()
                .get_where(
                    &mut conn,
                    &format!(
                        "`charid` = {char_id} AND `is_buried` = 1 ORDER BY `time_of_death` LIMIT 1"
                    ),
                )
                .await,
            "SummonBuriedCharacterCorpses",
        );
        drop(conn);
        for mut cc in rows {
            (cc.x, cc.y, cc.z, cc.heading) = (pos[0], pos[1], pos[2], pos[3]);
            let Some(mut corpse) = self.corpse_from_row(&cc).await else {
                continue;
            };
            corpse.decay = Timer::new(self.rules.i("Character:CorpseDecayTime").max(1) as u32);
            // Fixed vs C++: unburied first. Spawned first, a write that failed left the row buried beside a
            // lootable corpse, and the next summon gave its items again.
            let Ok(mut conn) = db.conn().await else {
                return;
            };
            let repo = db.repo::<CharacterCorpses>();
            let mut unburied = crate::db::ok(
                repo.unbury_corpse(
                    &mut conn,
                    cc.id,
                    zone_id as i16,
                    instance_id as u16,
                    pos[0],
                    pos[1],
                    pos[2],
                    pos[3],
                    None,
                )
                .await,
                "UnburyCharacterCorpse",
            ) > 0;
            // a lost reply: the row says whether it was done
            if !unburied && let Ok(mut conn) = db.conn().await {
                unburied = repo.find_one(&mut conn, cc.id).await.is_ok_and(|r| {
                    r.id == cc.id
                        && r.is_buried == 0
                        && (r.zone_id, r.instance_id) == (zone_id as i16, instance_id as u16)
                });
            }
            if !unburied {
                log!(
                    Error,
                    "Unable to unbury a summoned player corpse_id [{}] for character_id [{char_id}]",
                    cc.id
                );
                continue;
            }
            let id = self.add_player_corpse(corpse, None);
            if let Some(c) = self.entity.corpses.get(&id) {
                let spawn = c.spawn;
                self.entity
                    .queue_clients(None, false, OP_NewSpawn, pod::bytes(&spawn));
            }
        }
    }

    /// Corpse::LoadCharacterCorpse: the corpse entity a `character_corpses` row describes
    pub(crate) async fn corpse_from_row(&mut self, cc: &CharacterCorpses) -> Option<Corpse> {
        if cc.id == 0 {
            return None;
        }
        let db = self.db.clone();
        let mut conn = db.conn().await.ok()?;
        // Fixed vs C++: a corpse whose items or age could not be read is not made (its rows stay, it
        // comes with the next load). Made without its items it is an empty corpse, which is deleted
        // with its stored items when its loot window closes; made without its age it decays in 2 s.
        let failed = |what: &str, e: &mysql_async::Error| {
            crate::db::note_err(e);
            log!(
                Error,
                "MySQL query failed ({what}): {e}; corpse [{}] of [{}] is not loaded",
                cc.id,
                cc.charname
            );
        };
        let rows = match db
            .repo::<CharacterCorpseItems>()
            .get_where(&mut conn, &format!("`corpse_id` = {}", cc.id))
            .await
        {
            Ok(r) => r,
            // no items table: no corpse has stored items
            Err(e) if crate::db::is_missing_table(&e) => vec![],
            Err(e) => {
                failed("LoadCharacterCorpse items", &e);
                return None;
            }
        };
        let decay_secs = db
            .repo::<CharacterCorpses>()
            .get_decay_timer(&mut conn, cc.id)
            .await
            .inspect_err(|e| failed("GetCharacterCorpseDecayTimer", e))
            .ok()?;
        drop(conn);
        let ids: Vec<u32> = rows
            .iter()
            .flat_map(|r| [r.item_id, r.aug_1, r.aug_2, r.aug_3, r.aug_4, r.aug_5])
            .filter(|&i| i != 0)
            .collect();
        self.load_items(ids).await;
        let mut loot = crate::corpse::CorpseLoot::empty(
            cc.level as u8,
            self.rules.i("NPC:CorpseUnlockTimer").max(0) as u32,
        );
        (loot.race, loot.gender) = (cc.race as u16, cc.gender as u8);
        (loot.texture, loot.helmtexture) = (cc.texture as u8, cc.helm_texture as u8);
        loot.size = cc.size as f32;
        loot.coin = Coin {
            copper: cc.copper,
            silver: cc.silver,
            gold: cc.gold,
            platinum: cc.platinum,
        };
        for r in &rows {
            let mut li = LootItem::new(r.item_id);
            li.equip_slot = r.equip_slot as i16;
            li.charges = r.charges as u16;
            li.lootslot = 0;
            li.augs = [r.aug_1, r.aug_2, r.aug_3, r.aug_4, r.aug_5, r.aug_6 as u32];
            li.attuned = r.attuned != 0;
            loot.items.push(li);
        }
        // LoadPlayerCorpseDecayTime
        let decay_rule = self.rules.i("Character:CorpseDecayTime").max(0) as u32;
        let decay_ms = if decay_secs > 0 && decay_rule > decay_secs.saturating_mul(1000) {
            decay_rule - decay_secs * 1000
        } else {
            2000
        };
        let owner_check = self.rules.i("Character:CorpseOwnerOnlineCheckTime").max(0) as u32 * 1000;
        let mut p =
            PlayerCorpseData::new(cc.charid, 0, cc.charname.clone().into_bytes(), owner_check);
        p.db_id = cc.id;
        // LoadPlayerCorpseDecayTime: what is left of the graveyard time after the time already spent
        if self.zone.as_ref().is_some_and(|z| z.graveyard_id != 0.0) {
            let gy_rule = self.rules.i("Zone:GraveyardTimeMS").max(0) as u32;
            let left = if decay_secs > 0 && gy_rule > decay_secs.saturating_mul(1000) {
                gy_rule - decay_secs * 1000
            } else {
                3000
            };
            p.graveyard_timer = Timer::new(left);
        }
        p.rezzable = cc.rezzable != 0;
        p.rezzed = cc.is_rezzed != 0;
        p.locked = cc.is_locked != 0;
        p.rezzed_exp = cc.exp;
        p.gm_exp = cc.gm_exp;
        p.remaining_rez_time = cc.rez_time;
        p.killed_by = cc.killed_by as u8;
        p.consent_guild = cc.guild_consent_id;
        p.tint = [
            cc.wc_1, cc.wc_2, cc.wc_3, cc.wc_4, cc.wc_5, cc.wc_6, cc.wc_7, cc.wc_8, cc.wc_9,
        ];
        if !cc.entity_variables.is_empty() {
            p.entity_variables = cc.entity_variables.clone();
        }
        p.owner_online = self
            .entity
            .clients
            .values()
            .any(|c| c.character_id == cc.charid);
        let mut spawn = player_corpse_spawn_struct();
        {
            let s = &mut spawn.spawn;
            s.race = cc.race;
            s.gender = cc.gender as u8;
            s.class_ = cc.class_ as u8;
            s.deity = cc.deity as u16;
            s.level = cc.level as u8;
            s.size = cc.size as f32;
            s.haircolor = cc.hair_color as u8;
            s.beardcolor = cc.beard_color as u8;
            s.eyecolor1 = cc.eye_color_1 as u8;
            s.eyecolor2 = cc.eye_color_2 as u8;
            s.hairstyle = cc.hair_style as u8;
            s.face = cc.face as u8;
            s.beard = cc.beard as u8;
            s.drakkin_heritage = cc.drakkin_heritage;
            s.drakkin_tattoo = cc.drakkin_tattoo;
            s.drakkin_details = cc.drakkin_details;
        }
        let (duel, res) = (
            self.rules.i("Character:DuelCorpseResTime").max(0) as u32,
            self.rules.i("Character:CorpseResTime").max(0) as u32,
        );
        let mut corpse = Corpse {
            position: [cc.x, cc.y, cc.z, cc.heading],
            spawn,
            decay: Timer::new(decay_ms.max(1)),
            loot,
            player: Some(p),
        };
        self.fill_corpse_equipment(&mut corpse);
        if let Some(p) = corpse.player.as_mut() {
            p.set_rez_timer(duel, res, false);
        }
        Some(corpse)
    }

    /// EntityList::AddCorpse: the corpse takes `id` (or a fresh entity id), its name and place
    pub(crate) fn add_player_corpse(&mut self, mut corpse: Corpse, id: Option<u16>) -> u16 {
        let id = id.unwrap_or_else(|| self.entity.get_free_id());
        if let Some(p) = &corpse.player {
            pod::strcpy(
                &mut corpse.spawn.spawn.name,
                &corpse_entity_name(&p.owner, id),
            );
        }
        corpse.spawn.spawn.spawnId = u32::from(id);
        set_spawn_position(&mut corpse);
        self.entity.corpses.insert(id, corpse);
        id
    }

    /// ZoneDatabase::LoadCharacterCorpses(zone_id, instance_id): at zone boot
    pub async fn load_character_corpses(&mut self) {
        let Some((zone_id, instance_id)) = self.zone.as_ref().map(|z| (z.zone_id, z.instance_id))
        else {
            return;
        };
        let shadow = if self.rules.b("Zone:EnableShadowrest") {
            " AND `is_buried` = 0"
        } else {
            ""
        };
        let db = self.db.clone();
        let Ok(mut conn) = db.conn().await else {
            return;
        };
        let rows = crate::db::ok(
            db.repo::<CharacterCorpses>()
                .get_where(
                    &mut conn,
                    &format!("`zone_id` = {zone_id} AND `instance_id` = {instance_id}{shadow}"),
                )
                .await,
            "LoadCharacterCorpses",
        );
        drop(conn);
        for cc in rows {
            if let Some(corpse) = self.corpse_from_row(&cc).await {
                self.add_player_corpse(corpse, None);
            }
        }
    }

    /// EntityList::GetCorpseByName
    pub(crate) fn corpse_by_name(&self, name: &[u8]) -> Option<u16> {
        self.entity.corpses.iter().find_map(|(&id, c)| {
            pod::cstr(&c.spawn.spawn.name)
                .eq_ignore_ascii_case(name)
                .then_some(id)
        })
    }

    /// Corpse::Process for a player corpse (the NPC half is in death.rs): the owner check, the rez
    /// timer and the decay. True = remove the corpse.
    pub(crate) async fn process_player_corpse(&mut self, id: u16) -> bool {
        let shadow = self.rules.b("Zone:EnableShadowrest");
        let (duel, res) = (
            self.rules.i("Character:DuelCorpseResTime").max(0) as u32,
            self.rules.i("Character:CorpseResTime").max(0) as u32,
        );
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let online: Vec<u32> = self
            .entity
            .clients
            .values()
            .map(|c| c.character_id)
            .collect();
        let (mut ask, mut save, depop, decayed);
        let mut to_graveyard = false;
        {
            let Some(c) = self.entity.corpses.get_mut(&id) else {
                return false;
            };
            let Some(p) = c.player.as_mut() else {
                return false;
            };
            ask = None;
            save = false;
            if c.loot.depop {
                depop = true;
                decayed = false;
                // ~Corpse saves a changed corpse that still has a row
                save = p.changed && p.db_id != 0;
            } else {
                depop = false;
                if p.check_owner_online_timer.check() && p.rezzable {
                    // CheckIsOwnerOnline: not in this zone, so ask world
                    if online.contains(&p.character_id) {
                        p.owner_online = true;
                    } else {
                        let mut b = vec![0u8; 75];
                        let n = p.owner.len().min(63);
                        b[..n].copy_from_slice(&p.owner[..n]);
                        b[64..68].copy_from_slice(&u32::from(id).to_le_bytes());
                        b[68..70].copy_from_slice(&(zone_id as u16).to_le_bytes());
                        b[71..75].copy_from_slice(&p.account_id.to_le_bytes());
                        ask = Some(b);
                    }
                }
                c.loot.process();
                if p.rezzable && p.check_rezzable_timer.check() {
                    if !p.owner_online {
                        // the owner is offline: the rez timer stops and keeps what is left
                        if p.rez_timer.enabled() {
                            p.remaining_rez_time = p.rez_timer.remaining();
                            p.rez_timer.disable();
                            p.changed = true;
                            save = true;
                        }
                    } else if p.rez_timer.enabled() {
                        p.remaining_rez_time = p.rez_timer.remaining();
                    } else {
                        p.set_rez_timer(duel, res, false);
                    }
                }
                if p.rez_timer.check() {
                    p.complete_resurrection(true);
                    save = true;
                }
                if std::mem::take(&mut p.save_now) {
                    save = true;
                }
                if p.retry.check() {
                    p.retry.disable();
                    save = true;
                }
                // the job is over: take its row, or its death save back
                if p.queued
                    .as_ref()
                    .is_some_and(|(_, job)| std::sync::Arc::strong_count(job) == 1)
                {
                    save = true;
                }
                to_graveyard = p.graveyard_timer.check();
                decayed = c.decay.check();
            }
        }
        if let Some(b) = ask {
            self.world.send(OP_IS_OWNER_ONLINE, &b);
        }
        if save {
            self.save_player_corpse(id).await;
        }
        if depop {
            return true;
        }
        if to_graveyard && self.move_player_corpse_to_graveyard(id).await {
            return true;
        }
        if !decayed {
            return false;
        }
        if let Some(c) = self.entity.corpses.get_mut(&id) {
            c.decay.disable();
        }
        let emptied = self
            .entity
            .corpses
            .get(&id)
            .is_some_and(|c| c.player.as_ref().is_some_and(|p| p.failed_deletes > 0));
        if !shadow || emptied {
            self.delete_player_corpse(id).await;
            return self.entity.corpses.get(&id).is_none_or(|c| c.loot.depop);
        }
        let db_id = self
            .entity
            .corpses
            .get(&id)
            .and_then(|c| c.player.as_ref())
            .map_or(0, |p| p.db_id);
        if self.bury_player_corpse(db_id).await {
            // Save() after the bury keeps the row, flagged buried by the database
            if let Some(p) = self
                .entity
                .corpses
                .get_mut(&id)
                .and_then(|c| c.player.as_mut())
            {
                p.db_id = 0;
            }
            return true;
        }
        // not buried: the corpse stays and tries again
        if let Some(c) = self.entity.corpses.get_mut(&id) {
            c.decay.start(1000);
        }
        false
    }

    /// ServerOP_IsOwnerOnline's answer: the corpse's owner is (not) online
    pub(crate) fn world_owner_online(&mut self, d: &[u8]) {
        if d.len() < 75 {
            return;
        }
        let corpse = u32::from_le_bytes(d[64..68].try_into().unwrap()) as u16;
        if let Some(p) = self
            .entity
            .corpses
            .get_mut(&corpse)
            .and_then(|c| c.player.as_mut())
        {
            p.owner_online = d[70] != 0;
        }
    }

    /// Mob::GMMove for a corpse: the new place, in the spawn and to every client
    pub(crate) fn gm_move_corpse(&mut self, id: u16, to: [f32; 3]) {
        // `GMMove(x, y, z)` has the heading 0.01 as its default (mob.h:734): every summon and drag turns the corpse to it
        self.gm_move_corpse_to(id, [to[0], to[1], to[2], 0.01]);
    }

    /// `GMMove(x, y, z, heading)`
    pub(crate) fn gm_move_corpse_to(&mut self, id: u16, to: [f32; 4]) {
        let Some(c) = self.entity.corpses.get_mut(&id) else {
            return;
        };
        c.position = to;
        set_spawn_position(c);
        use crate::client::{float_to_eq10, float_to_eq12, float_to_eq19};
        let mut u: crate::structs::emu::PlayerPositionUpdateServer_Struct = pod::zeroed();
        u.spawn_id = id;
        u.set_x_pos(float_to_eq19(c.position[0]));
        u.set_y_pos(float_to_eq19(c.position[1]));
        u.set_z_pos(float_to_eq19(c.position[2]));
        u.set_heading(float_to_eq12(c.position[3]));
        u.set_delta_heading(float_to_eq10(0.0));
        self.entity
            .queue_clients(None, false, OP_ClientUpdate, pod::bytes(&u));
    }

    /// Corpse::Summon(client, spell = false, check_distance)
    pub(crate) async fn summon_corpse(
        &mut self,
        id: u16,
        corpse: u16,
        check_distance: bool,
    ) -> bool {
        let Some(me) = self.entity.clients.get(&id) else {
            return false;
        };
        let (cid, name, pos, admin, guild) = (
            me.character_id,
            me.name.clone(),
            me.position,
            me.admin,
            me.guild_id,
        );
        let group = self
            .groups
            .get_group_by_client_name(&String::from_utf8_lossy(&name))
            .map_or(0, |g| g.id);
        let raid = self
            .raids
            .by_member(&String::from_utf8_lossy(&name))
            .map_or(0, |r| r.id);
        let Some(c) = self.entity.corpses.get_mut(&corpse) else {
            return false;
        };
        let Some(p) = c.player.as_mut() else {
            return false;
        };
        let (dx, dy) = (pos[0] - c.position[0], pos[1] - c.position[1]);
        let near = !check_distance || dx * dx + dy * dy <= 10000.0;
        let denied = if p.character_id == cid {
            if p.locked && admin < crate::chat::STATUS_GM_ADMIN {
                if let Some(cl) = self.cl(id) {
                    cl.message(chat::RED, "That corpse is locked by a GM.");
                }
                return false;
            }
            false
        } else {
            !p.is_consented(&name, guild, group, raid)
        };
        if denied {
            if let Some(cl) = self.cl(id) {
                cl.message_string(chat::RED, CONSENT_DENIED);
            }
            return false;
        }
        if !near {
            if let Some(cl) = self.cl(id) {
                cl.message_string(chat::RED, CORPSE_TOO_FAR);
            }
            return false;
        }
        p.changed = true;
        self.gm_move_corpse(corpse, [pos[0], pos[1], pos[2]]);
        self.save_player_corpse(corpse).await;
        true
    }

    /// Client::Handle_OP_CorpseDrag
    pub(crate) async fn handle_corpse_drag(&mut self, id: u16, d: &[u8]) {
        let max = self.rules.i("Character:MaxDraggedCorpses").max(0) as usize;
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        if me.dragged_corpses.len() >= max {
            if let Some(c) = self.cl(id) {
                c.message_string(chat::RED, CORPSEDRAG_LIMIT);
            }
            return;
        }
        if d.len() != 152 {
            log!(
                Error,
                "Wrong size: OP_CorpseDrag, size={}, expected 152",
                d.len()
            );
            return;
        }
        let name = pod::cstr_u8(&d[..64]);
        let Some(corpse) = self.corpse_by_name(&name) else {
            return;
        };
        let Some(c) = self.entity.corpses.get(&corpse) else {
            return;
        };
        if c.player.is_none() || c.loot.being_looted_by.is_some() {
            return;
        }
        let clean = pod::cstr(&c.spawn.spawn.name);
        let dragger = self
            .entity
            .clients
            .values()
            .find(|cl| cl.is_dragging_corpse(corpse))
            .map(|cl| cl.id);
        if let Some(other) = dragger {
            if let Some(cl) = self.cl(id) {
                cl.message_string_args(
                    chat::DEFAULT_TEXT,
                    if other == id {
                        CORPSEDRAG_ALREADY
                    } else {
                        CORPSEDRAG_SOMEONE_ELSE
                    },
                    &[&clean],
                );
            }
            return;
        }
        if !self.summon_corpse(id, corpse, true).await {
            return;
        }
        if let Some(cl) = self.cl(id) {
            cl.dragged_corpses
                .push((String::from_utf8_lossy(&name).into_owned(), corpse));
            cl.message_string_args(chat::DEFAULT_TEXT, CORPSEDRAG_BEGIN, &[&name]);
        }
    }

    /// Client::Handle_OP_CorpseDrop
    pub(crate) fn handle_corpse_drop(&mut self, id: u16, d: &[u8]) {
        let Some(c) = self.cl(id) else { return };
        if d.len() == 1 {
            c.message_string(chat::DEFAULT_TEXT, CORPSEDRAG_STOPALL);
            c.clear_dragged_corpses();
            return;
        }
        let name = pod::cstr_u8(d);
        if let Some(i) = c
            .dragged_corpses
            .iter()
            .position(|(n, _)| n.as_bytes().eq_ignore_ascii_case(&name))
        {
            c.message_string(chat::DEFAULT_TEXT, CORPSEDRAG_STOP);
            c.dragged_corpses.remove(i);
        }
    }

    /// What `Handle_OP_ClientUpdate` does at client_packet.cpp:4937 once `handle_client_update` got there (not for a feared
    /// client, a bad packet, another spawn's update): the dragged corpses follow, to where the client was before this update.
    pub(crate) async fn drag_after_update(&mut self, id: u16) {
        let from = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.drag_corpses_from.take());
        if let Some(pos) = from {
            Box::pin(self.drag_corpses(id, pos)).await;
        }
    }

    /// Client::DragCorpses: the corpses the client drags are brought to `pos` (its `m_Position`) when they are too far
    pub(crate) async fn drag_corpses(&mut self, id: u16, pos: [f32; 4]) {
        let dist = self.rules.r("Character:DragCorpseDistance");
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let dragged: Vec<(String, u16)> = me.dragged_corpses.clone();
        for (name, corpse) in dragged {
            let near = self
                .entity
                .corpses
                .get(&corpse)
                .filter(|c| c.player.is_some())
                .map(|c| {
                    let (dx, dy) = (pos[0] - c.position[0], pos[1] - c.position[1]);
                    (dx * dx + dy * dy <= dist, c.loot.being_looted_by.is_some())
                });
            if near.is_some_and(|(near, _)| near) {
                continue;
            }
            let moved = match near {
                // `Corpse::Summon(this)` takes the client's `m_Position`, which is where the client was before the update
                Some((_, false)) => {
                    let now = self.cl(id).map(|c| std::mem::replace(&mut c.position, pos));
                    let moved = self.summon_corpse(id, corpse, false).await;
                    if let (Some(now), Some(c)) = (now, self.cl(id)) {
                        c.position = now;
                    }
                    moved
                }
                _ => false,
            };
            if !moved && let Some(c) = self.cl(id) {
                c.message_string(chat::DEFAULT_TEXT, CORPSEDRAG_STOP);
                c.dragged_corpses.retain(|(n, _)| *n != name);
            }
        }
    }

    /// Client::Handle_OP_Consent / Handle_OP_ConsentDeny
    pub(crate) fn handle_consent(&mut self, id: u16, d: &[u8], deny: bool) {
        if d.len() >= 64 {
            return;
        }
        let name = String::from_utf8_lossy(&pod::cstr_u8(d)).into_owned();
        self.consent_corpses(id, &name, deny);
    }

    /// Client::ConsentCorpses
    pub(crate) fn consent_corpses(&mut self, id: u16, grant: &str, deny: bool) {
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let (owner, guild, char_id) = (me.name.clone(), me.guild_id, me.character_id);
        let owner_name = String::from_utf8_lossy(&owner).into_owned();
        let group = self
            .groups
            .get_group_by_client_name(&owner_name)
            .map_or(0, |g| g.id);
        let raid = self.raids.by_member(&owner_name).map_or(0, |r| r.id);
        let Some(c) = self.cl(id) else { return };
        if owner.eq_ignore_ascii_case(grant.as_bytes()) {
            c.message_string(chat::RED, CONSENT_YOURSELF);
            return;
        }
        if !c.consent_throttle_timer.check() {
            c.message_string(chat::RED, CONSENT_WAIT);
            return;
        }
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let (kind, consent_id) = match grant.to_ascii_lowercase().as_str() {
            "group" => (consent::GROUP, if deny { 0 } else { group }),
            "raid" => (consent::RAID, if deny { 0 } else { raid }),
            "guild" => (3, if deny { 0 } else { guild }),
            _ => (consent::NORMAL, 0),
        };
        if kind == 3 && tokio::runtime::Handle::try_current().is_ok() {
            // ZoneDatabase::UpdateCharacterCorpseConsent: buried or unloaded corpses see the new consent too
            let db = self.db.clone();
            tokio::spawn(async move {
                let _ = db
                    .raw(&format!(
                        "UPDATE `{}` SET `guild_consent_id` = {consent_id} WHERE `charid` = {char_id}",
                        db.t("character_corpses")
                    ))
                    .await;
            });
        }
        let mut b = vec![0u8; 172];
        let n = grant.len().min(63);
        b[..n].copy_from_slice(&grant.as_bytes()[..n]);
        let n = owner.len().min(63);
        b[64..64 + n].copy_from_slice(&owner[..n]);
        b[128..135].copy_from_slice(b"Unknown");
        b[160] = u8::from(!deny);
        b[161..165].copy_from_slice(&zone_id.to_le_bytes());
        b[165..167].copy_from_slice(&(instance_id as u16).to_le_bytes());
        b[167] = kind;
        b[168..172].copy_from_slice(&consent_id.to_le_bytes());
        // the C++ always goes through world; without a link this zone applies it itself
        if !self.world.send(OP_CONSENT, &b) {
            self.world_consent(&b);
        }
    }

    /// ServerOP_Consent (WorldServer::HandleMessage): the owner's corpses in this zone take the
    /// consent, and a reply goes to world (or, without a link, straight to the clients)
    pub(crate) fn world_consent(&mut self, d: &[u8]) {
        if d.len() < 172 {
            return;
        }
        let grant = String::from_utf8_lossy(&pod::cstr_u8(&d[..64])).into_owned();
        let owner = pod::cstr_u8(&d[64..128]);
        let (permission, kind) = (d[160], d[167]);
        let id = u32::from_le_bytes(d[168..172].try_into().unwrap());
        let mut found = false;
        for c in self.entity.corpses.values_mut() {
            let Some(p) = c.player.as_mut().filter(|p| p.owner == owner) else {
                continue;
            };
            match kind {
                consent::NORMAL if permission == 1 => p.add_consent_name(&grant),
                consent::NORMAL => p.remove_consent_name(&grant),
                consent::GROUP => p.consent_group = id,
                consent::RAID => p.consent_raid = id,
                _ => p.consent_guild = id,
            }
            found = true;
        }
        if found {
            let mut r = d[..172].to_vec();
            let long = self
                .zone
                .as_ref()
                .map(|z| z.long_name.clone())
                .unwrap_or_default();
            r[128..160].fill(0);
            let n = long.len().min(31);
            r[128..128 + n].copy_from_slice(&long.as_bytes()[..n]);
            if !self.world.send(OP_CONSENT_RESPONSE, &r) {
                self.world_consent_response(&r);
            }
        }
    }

    /// ServerOP_Consent_Response: OP_ConsentResponse to the owner and the grantee
    pub(crate) fn world_consent_response(&mut self, d: &[u8]) {
        if d.len() < 172 {
            return;
        }
        let grant = pod::cstr_u8(&d[..64]);
        let owner = pod::cstr_u8(&d[64..128]);
        let kind = d[167];
        let mut b = vec![0u8; 161];
        b[..128].copy_from_slice(&d[..128]);
        b[128] = d[160];
        b[129..161].copy_from_slice(&d[128..160]);
        let who = [Some(owner), (kind == consent::NORMAL).then_some(grant)];
        for w in who.into_iter().flatten() {
            if let Some(i) = self.entity.by_name(&w)
                && let Some(c) = self.cl(i)
            {
                c.queue(OP_ConsentResponse, b.clone());
            }
        }
    }

    /// Corpse::CastRezz: the resurrection offer for the owner of corpse `corpse`, cast by
    /// `caster` with `spell_id`. This is the entry point a resurrection spell effect calls. The
    /// offer reaches the owner through world (or this zone, without a link).
    pub async fn cast_rezz(&mut self, caster: u16, corpse: u16, spell_id: u16) {
        let Some(db_id) = self
            .entity
            .corpses
            .get(&corpse)
            .and_then(|c| c.player.as_ref())
            .map(|p| p.db_id)
        else {
            return;
        };
        let db = self.db.clone();
        // the C++ refreshes the corpse's rezzed state from the database
        let row = match db.conn().await {
            Ok(mut conn) => crate::db::ok(
                db.repo::<CharacterCorpses>()
                    .find_one(&mut conn, db_id)
                    .await,
                "CastRezz",
            ),
            Err(_) => CharacterCorpses::default(),
        };
        let say = |s: &mut Server, id: u32| {
            if let Some(c) = s.cl(caster) {
                c.message_string(chat::WHITE, id);
            }
        };
        let Some(row) = Some(row).filter(|r| r.id != 0) else {
            say(self, REZZ_ALREADY_PENDING);
            return;
        };
        let gm = self.entity.clients.get(&caster).is_some_and(|c| c.get_gm());
        let (rezzable, rezzed) = (row.rezzable != 0, row.is_rezzed != 0);
        let (mut exp, mut gm_exp) = (row.exp, row.gm_exp);
        if !rezzable {
            if !gm {
                say(self, REZZ_ALREADY_PENDING);
                say(self, CORPSE_TOO_OLD);
                return;
            }
            if let Some(c) = self.cl(caster) {
                c.message(
                    chat::WHITE,
                    "Your GM flag allows you to resurrect this corpse.",
                );
            }
        }
        if rezzed && self.entity.clients.contains_key(&caster) {
            exp = 0;
            if gm {
                exp = gm_exp;
                gm_exp = 0;
                if let Some(c) = self.cl(caster) {
                    c.message(
                        chat::WHITE,
                        "Your GM flag allows you to resurrect this corpse and return experience.",
                    );
                }
            }
        }
        let Some(c) = self.entity.corpses.get_mut(&corpse) else {
            return;
        };
        let Some(p) = c.player.as_mut() else { return };
        p.rezzed_exp = exp;
        p.gm_exp = gm_exp;
        p.rezzable = rezzable;
        p.rezzed = rezzed;
        let mut r: Resurrect_Struct = eq_rof2::pod::zeroed();
        pod::strn0cpy(&mut r.your_name, &p.owner);
        pod::strn0cpy(&mut r.corpse_name, &pod::cstr(&c.spawn.spawn.name));
        // `GetFixedZ(m_Position)`: the corpse's z on the map's ground, by its own z offset
        let sp = c.spawn.spawn;
        let size = if sp.size > 0.0 {
            sp.size
        } else {
            crate::npc::race_gender_default_height(sp.race as i32, i32::from(sp.gender))
        };
        let z_offset =
            (0.2 * f64::from(size) * f64::from(crate::npc::z_offset_factor(sp.race as u16))) as f32;
        let own = eq_map::Vec3::new(c.position[0], c.position[1], c.position[2]);
        r.z = match self.zone.as_ref() {
            Some(z) => crate::movement::fixed_z(
                z.spawns.map.as_ref(),
                z.spawns.water.as_ref(),
                own,
                sp.flymode == crate::npc::GRAVITY_FLYING as u8,
                z_offset,
                own,
                5,
            ),
            None => own.z,
        };
        (r.x, r.y) = (c.position[0], c.position[1]);
        if let Some(cl) = self.entity.clients.get(&caster) {
            pod::strn0cpy(&mut r.rezzer_name, &cl.name);
        } else if let Some(n) = self.entity.npcs.get(&caster) {
            pod::strn0cpy(&mut r.rezzer_name, &n.name);
        }
        if let Some(z) = &self.zone {
            r.zone_id = z.zone_id as u16;
            r.instance_id = z.instance_id as u16;
        }
        r.spellid = u32::from(spell_id);
        // WorldServer::RezzPlayer: RezzPlayer_Struct { dbid, exp, rezzopcode, rez }
        let b = rezz_player_packet(db_id, exp, OP_RezzRequest.0, &r);
        if !self.world.send(OP_REZZ_PLAYER, &b) {
            self.world_rezz_player(&b);
        }
    }

    /// ServerOP_RezzPlayer (WorldServer::HandleMessage)
    pub(crate) fn world_rezz_player(&mut self, d: &[u8]) {
        if d.len() < 238 {
            return;
        }
        let dbid = u32::from_le_bytes(d[0..4].try_into().unwrap());
        let exp = u32::from_le_bytes(d[4..8].try_into().unwrap());
        let op = u16::from_le_bytes(d[8..10].try_into().unwrap());
        let Ok(r) = eq_rof2::pod::read::<Resurrect_Struct>(&d[10..238]) else {
            return;
        };
        if op == OP_RezzRequest.0 {
            // the request reached the zone the player is in: their client gets the offer
            let your = pod::cstr(&r.your_name);
            let Some(id) = self.entity.by_name(&your) else {
                return;
            };
            let rezzer = pod::cstr(&r.rezzer_name);
            let Some(c) = self.cl(id) else { return };
            if c.pending_rezz_spell_id > 0 {
                let mut b = rezzer.clone();
                b.push(0);
                self.world.send(OP_REZZ_PLAYER_REJECT, &b);
                self.world_rezz_reject(&rezzer);
                return;
            }
            c.pending_rezz_exp = exp as i32;
            c.pending_rezz_corpse_db_id = dbid;
            c.pending_rezz_spell_id = r.spellid as u16;
            c.pending_rezz_loc = (
                u32::from(r.zone_id),
                u32::from(r.instance_id),
                [r.x, r.y, r.z],
            );
            c.pending_rezz_corpse_name =
                String::from_utf8_lossy(&pod::cstr(&r.corpse_name)).into_owned();
            c.queue(OP_RezzRequest, eq_rof2::pod::to_vec(&r));
        } else if op == OP_RezzComplete.0 {
            // the answer came back to the zone the corpse is in: the corpse is the one the offer
            // named (database id), never a name a client typed
            // a spell that only summons the player to the corpse (SE_SummonToCorpse) leaves the corpse
            // open to a resurrection
            let summon_only = self.spells.get(r.spellid as u16).is_some_and(|e| {
                e.formula
                    .effect_id
                    .contains(&crate::spell_corpse::SE_SUMMON_TO_CORPSE)
            });
            if !summon_only
                && let Some(p) = self
                    .entity
                    .corpses
                    .values_mut()
                    .filter_map(|c| c.player.as_mut())
                    .find(|p| p.db_id == dbid && dbid != 0)
            {
                p.rezzed = true;
                p.complete_resurrection(false);
                p.save_now = true;
            }
        }
    }

    /// ServerOP_RezzPlayerReject: "you were unable to restore the corpse" to the rezzer
    pub(crate) fn world_rezz_reject(&mut self, rezzer: &[u8]) {
        if let Some(i) = self.entity.by_name(rezzer)
            && let Some(c) = self.cl(i)
        {
            c.message_string(CHAT_SPELL_WORN_OFF, REZZ_ALREADY_PENDING);
        }
    }

    /// Client::Handle_OP_RezzAnswer
    pub(crate) async fn handle_rezz_answer(&mut self, id: u16, d: &[u8]) {
        let Ok(mut r) = eq_rof2::pod::read::<Resurrect_Struct>(d) else {
            log!(
                Error,
                "Wrong size: OP_RezzAnswer, size={}, expected 228",
                d.len()
            );
            return;
        };
        // only the offer the server made counts: the spell, the place and the corpse come from
        // it, whatever the packet says (upstream trusts them: client_process.cpp OPRezzAnswer)
        let Some(c) = self.cl(id) else { return };
        if c.pending_rezz_exp < 0 || c.pending_rezz_spell_id == 0 {
            log!(Debug, "Unexpected OP_RezzAnswer. Ignoring it");
            c.message(chat::RED, "You have already been resurrected.\n");
            return;
        }
        let (spell, (zone, instance, pos), dbid) = (
            c.pending_rezz_spell_id,
            c.pending_rezz_loc,
            c.pending_rezz_corpse_db_id,
        );
        let corpse_name = c.pending_rezz_corpse_name.clone();
        let action = r.action;
        if action == 1 {
            if !self.mark_rezzed(id).await {
                return;
            }
            self.pe_rez(id, &pod::cstr(&{ r.rezzer_name }), spell);
        }
        self.rezz_answer(id, action, spell, zone, instance, pos)
            .await;
        if action == 1 {
            // OP_RezzComplete goes to the zone the corpse is in, through world
            pod::strn0cpy(&mut r.corpse_name, corpse_name.as_bytes());
            r.spellid = u32::from(spell);
            let b = rezz_player_packet(dbid, 0, OP_RezzComplete.0, &r);
            if !self.world.send(OP_REZZ_PLAYER, &b) {
                self.world_rezz_player(&b);
            }
        }
    }

    /// The offered corpse is marked as resurrected in the database (it may be buried, or its zone shut
    /// down), before anything of the rez is given. False, and the offer is over, when it could not be: an
    /// unmarked corpse can be resurrected again, for the experience again.
    pub(crate) async fn mark_rezzed(&mut self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let (pending, db_id) = (c.pending_rezz_exp, c.pending_rezz_corpse_db_id);
        if pending < 0 {
            return true;
        }
        let db = self.db.clone();
        let repo = db.repo::<CharacterCorpses>();
        let mut marked = match db.conn().await {
            Ok(mut conn) => {
                let r = repo.resurrect_corpse(&mut conn, db_id).await;
                crate::db::ok(r.map(Some), "MarkCorpseAsResurrected").is_some()
            }
            Err(e) => {
                log!(
                    Error,
                    "MySQL connection failed (MarkCorpseAsResurrected): {e}"
                );
                false
            }
        };
        // the answer may be what was lost: refusing a mark that is there loses the experience
        if !marked && let Ok(mut conn) = db.conn().await {
            let filter = format!("`id` = {db_id} AND `is_rezzed` = 1");
            let n = repo.count(&mut conn, &filter).await;
            marked = crate::db::ok(n, "MarkCorpseAsResurrected") > 0;
        }
        // (without a row, or without experience to give, there is nothing to get twice)
        if marked || db_id == 0 || pending == 0 {
            return true;
        }
        if let Some(c) = self.cl(id) {
            c.pending_rezz_exp = -1;
            c.pending_rezz_spell_id = 0;
            c.message(chat::RED, "The resurrection failed. Please try again.");
        }
        false
    }

    /// Client::OPRezzAnswer (the caller has `mark_rezzed`)
    pub(crate) async fn rezz_answer(
        &mut self,
        id: u16,
        action: u32,
        spell_id: u16,
        zone_id: u32,
        instance_id: u32,
        pos: [f32; 3],
    ) {
        let Some(c) = self.cl(id) else { return };
        if c.pending_rezz_exp < 0 {
            // pending is -1 when no OP_RezzAnswer is expected
            c.message(chat::RED, "You have already been resurrected.\n");
            return;
        }
        let pending = c.pending_rezz_exp;
        if action == 1 {
            let percent = self
                .spells
                .get(spell_id)
                .map_or(0, |s| s.formula.base_value[0]);
            self.rez_restore_vitals(id, spell_id).await;
            let restored = rez_exp_restore(pending, percent);
            if restored > 0 {
                self.add_resurrection_exp(id, restored).await;
            }
            // MovePC(zone, instance, x, y, z, heading, ZoneSolicited): to the corpse
            let heading = self.entity.clients.get(&id).map_or(0.0, |c| c.position[3]);
            self.move_pc(id, zone_id, instance_id, [pos[0], pos[1], pos[2], heading]);
        }
        if let Some(c) = self.cl(id) {
            c.pending_rezz_exp = -1;
            c.pending_rezz_spell_id = 0;
        }
    }

    /// The hit points, mana and endurance a resurrection leaves (Client::OPRezzAnswer), and the
    /// resurrection sickness buff when the spells table has it.
    async fn rez_restore_vitals(&mut self, id: u16, spell_id: u16) {
        let sickness_rule = self.rules.b("Character:UseResurrectionSickness");
        let sickness = if self.rules.b("Character:UseOldRaceRezEffects")
            && self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| matches!(c.race, 2 | 8 | 9 | 10))
        {
            self.rules.i("Character:OldResurrectionSicknessSpellID")
        } else {
            self.rules.i("Character:ResurrectionSicknessSpellID")
        };
        let fade = self.rules.b("Spells:BuffsFadeOnDeath");
        // GetSpellEffectDescriptionNumber
        let desc = self
            .spells
            .get(spell_id)
            .map_or(-1, |s| s.extra.ints.effect_desc_num);
        // client_process.cpp:1070: `rule && 82 || 39067`, so 39067 is sick with the rule off too
        if sickness_rule && desc == 82 || desc == 39067 {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.set_hp(c.max_hp / 5);
                c.set_mana(0);
            }
            if fade {
                self.fade_non_persist_buffs(id);
            }
            self.land_rez_sickness(id, sickness as u16).await;
        } else if spell_id == 2738 {
            // Divine Resurrection (SPELL_DIVINE_REZ): the buffs fade, then everything is restored
            if fade {
                self.fade_non_persist_buffs(id);
            }
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.set_hp(c.max_hp);
                c.set_mana(c.max_mana);
                c.set_endurance(c.max_end);
            }
        } else {
            // the buffs fade here only under UseResurrectionSickness, and only here is a sickness
            // the player already carries (looked for first) landed again (client_process.cpp:1079)
            if sickness_rule {
                let had_sickness = self.has_rez_sickness(id);
                if fade {
                    self.fade_non_persist_buffs(id);
                }
                if had_sickness {
                    self.land_rez_sickness(id, sickness as u16).await;
                }
            }
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.set_hp(c.max_hp / 20);
                c.set_mana(c.max_mana / 20);
                c.set_endurance(c.max_end / 20);
            }
        }
    }

    /// IsResurrectionSicknessSpell on a buff the client carries
    fn has_rez_sickness(&self, id: u16) -> bool {
        let rez = [
            self.rules.i("Character:ResurrectionSicknessSpellID"),
            self.rules.i("Character:OldResurrectionSicknessSpellID"),
        ];
        self.entity.clients.get(&id).is_some_and(|c| {
            c.buffs
                .slots
                .iter()
                .flatten()
                .any(|b| rez.contains(&i32::from(b.row.spell_id)))
        })
    }

    /// SpellOnTarget(rez sickness, self)
    async fn land_rez_sickness(&mut self, id: u16, spell: u16) {
        let Some(entry) = self.spells.get(spell).cloned() else {
            return;
        };
        let Some(m) = self.spell_mob(id) else { return };
        self.land_spell(id, id, &m, &entry).await;
    }

    /// `Mob::BuffFadeDetrimental`: every detrimental buff fades
    pub(crate) fn fade_detrimental_buffs(&mut self, id: u16) {
        let Some(buffs) = self.entity.mob_ref(id).map(|b| &b.buffs) else {
            return;
        };
        let slots: Vec<usize> = buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, b)| {
                b.as_ref()
                    .filter(|b| {
                        self.spells
                            .get(b.row.spell_id)
                            .is_some_and(|sp| !sp.is_beneficial())
                    })
                    .map(|_| slot)
            })
            .collect();
        for slot in slots {
            self.fade_spell_buff(id, slot);
        }
    }

    /// BuffFadeNonPersistDeath
    pub(crate) fn fade_non_persist_buffs(&mut self, id: u16) {
        // a client or an NPC (Mob::BuffFadeNonPersistDeath); a client is already dead when Client::Death
        // fades its buffs, which spell_mob would refuse
        let m = if let Some(c) = self.entity.clients.get(&id) {
            crate::combat::client_mob(c, &self.combat_data, &self.rules)
        } else if let Some(m) = self.spell_mob(id) {
            m
        } else {
            return;
        };
        let Some(buffs) = self.entity.mob_ref(id).map(|b| &b.buffs) else {
            return;
        };
        // Mob::HasPersistDeathIllusion: with IllusionPersistence above 1 (or the rule) a beneficial illusion stays
        let persist = [&m.spellbonuses, &m.aabonuses, &m.itembonuses]
            .iter()
            .any(|b| b.illusion_persistence > 1)
            || self.rules.b("Spells:IllusionsAlwaysPersist");
        let keeps_illusion = |spell_id: u16| {
            persist
                && !matches!(spell_id, 287 | 601)
                && self
                    .spells
                    .get(spell_id)
                    .is_some_and(|sp| sp.formula.effect_id.contains(&58) && sp.is_beneficial())
        };
        let slots: Vec<usize> = buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, b)| {
                b.as_ref()
                    .filter(|b| {
                        // (the buff's `persistent` flag, which `SetIllusion` sets under any IllusionPersistence, is not read here:
                        // only `HasPersistDeathIllusion` keeps an illusion)
                        !keeps_illusion(b.row.spell_id)
                            // IsPersistDeathSpell
                            && !self
                                .spells
                                .get(b.row.spell_id)
                                .is_some_and(|sp| sp.persist_death)
                    })
                    .map(|_| slot)
            })
            .collect();
        for slot in slots {
            self.fade_spell_buff(id, slot);
        }
    }

    /// SetEXP(ExpSource::Resurrection, exp + restored): the experience a rez returns
    pub(crate) async fn add_resurrection_exp(&mut self, id: u16, restored: i32) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let (old_level, old_exp) = (c.level, c.pp.exp);
        let xp = u64::from(c.pp.exp) + restored.max(0) as u64;
        // SetEXP's gain message before the level is recomputed: the resurrection forms
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        let (f, r) = (self.rules.f(), &self.rules.formula);
        let span = f
            .exp_for_level(&m, r, u16::from(old_level) + 1)
            .saturating_sub(f.exp_for_level(&m, r, u16::from(old_level)));
        let gained = xp.saturating_sub(u64::from(c.pp.exp));
        crate::death::set_exp(
            c,
            &self.combat_data,
            &self.rules,
            xp,
            crate::death::EXP_SOURCE_RESURRECTION,
        );
        if gained > 0 {
            const REZ_REGAIN: u32 = 289;
            let show = self.rules.i("Character:ShowExpValues");
            let (amount, percent) = crate::quest::exp_amount_texts(
                show,
                gained,
                0,
                gained as f32 / span.max(1) as f32 * 100.0,
                0.0,
            );
            if show > 0 {
                c.message(
                    334,
                    &format!("You regain {amount} experience from resurrection. {percent}"),
                );
            } else {
                c.message_string(334, REZ_REGAIN);
            }
        }
        self.client_exp_changed(id, old_level, old_exp).await;
        self.client_save_character_data(id).await;
    }
}

/// WorldServer::RezzPlayer's RezzPlayer_Struct { dbid, exp, rezzopcode, rez }
pub(crate) fn rezz_player_packet(
    dbid: u32,
    exp: u32,
    opcode: u16,
    r: &Resurrect_Struct,
) -> Vec<u8> {
    let mut b = vec![];
    b.extend(dbid.to_le_bytes());
    b.extend(exp.to_le_bytes());
    b.extend(opcode.to_le_bytes());
    b.extend(eq_rof2::pod::bytes(r));
    b
}

/// The death's inventory and coin writes, the corpse row and its items, all or nothing. Returns the
/// row's id, also when an earlier try made it and its COMMIT's reply was lost. Another death of the
/// same second is not taken for this one.
async fn write_new_corpse(
    db: &Db,
    owner: u32,
    row: &CharacterCorpses,
    items: &[CharacterCorpseItems],
    death: &DeathSave,
) -> crate::db::R<u32> {
    use eq_db_repos::repo::query_affected;
    use std::sync::atomic::Ordering::SeqCst;
    let mut c = db.conn().await?;
    let corpses = db.repo::<CharacterCorpses>();
    let tried = death.row.load(SeqCst);
    if tried != 0 {
        let made = format!("`id` = {tried} AND `charid` = {owner}");
        let old = corpses.get_where(&mut c, &made).await?;
        if old.iter().any(|o| o.time_of_death == row.time_of_death) {
            return Ok(tried);
        }
        death.row.store(0, SeqCst);
    }
    // as in the currency save: no exit hands the pool an open transaction
    c.reset_connection(true);
    query_affected(&mut c, "START TRANSACTION").await?;
    let made: crate::db::R<u32> = async {
        for op in &death.inv {
            crate::inventory::write_op(db, &mut c, owner, op).await?;
        }
        let v = death.coin.map(|c| c.max(0));
        query_affected(
            &mut c,
            &format!(
                "UPDATE {} SET platinum = {}, gold = {}, silver = {}, copper = {}, platinum_cursor = {}, gold_cursor = {}, silver_cursor = {}, copper_cursor = {} WHERE id = {owner}",
                db.t("character_currency"),
                v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]
            ),
        )
        .await?;
        let row = CharacterCorpses {
            entity_variables: String::new(),
            ..row.clone()
        };
        let id = db.repo::<CharacterCorpses>().insert_one(&mut c, row).await?.id;
        let mut items = items.to_vec();
        for i in &mut items {
            i.corpse_id = id;
        }
        if !items.is_empty() {
            db.repo::<CharacterCorpseItems>()
                .replace_many(&mut c, &items)
                .await?;
        }
        death.row.store(id, SeqCst);
        Ok(id)
    }
    .await;
    // (a connection that is gone has rolled back by itself)
    let end = if made.is_ok() { "COMMIT" } else { "ROLLBACK" };
    let ended = query_affected(&mut c, end).await;
    if ended.is_ok() {
        c.reset_connection(false);
    }
    let id = made?;
    ended?;
    Ok(id)
}

/// ZoneDatabase::DeleteItemOffCharacterCorpse: the stored item of a player corpse; a failure is counted (a job of the save queue runs again).
pub(crate) async fn delete_corpse_item_row(db: &Db, db_id: u32, equip_slot: i16, item_id: u32) {
    let r = async {
        let mut conn = db.conn().await?;
        db.repo::<CharacterCorpseItems>()
            .delete_where(
                &mut conn,
                &format!(
                    "`corpse_id` = {db_id} AND `equip_slot` = {equip_slot} AND `item_id` = {item_id} LIMIT 1"
                ),
            )
            .await
    }
    .await;
    crate::db::ok(r, "DeleteItemOffCharacterCorpse");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        Rules::default()
    }

    /// Corpse::Corpse(client): what the death takes is not queued on its own; it waits on the corpse (DeathSave)
    /// to be written with it in one transaction: the emptied slots, the cursor, the coin at 0. Before, the
    /// inventory rows were cleared by queued saves and the coin only at the next save, so a crash could leave
    /// the items nowhere or the coin twice.
    /// `Client::OPRezzAnswer`: a rez that is not the sickness kind still fades the buffs
    /// of the player under `UseResurrectionSickness`. Before, the buffs stayed.
    #[tokio::test]
    async fn a_plain_rez_fades_the_buffs_under_the_sickness_rule() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.max_hp = 1000;
        c.buffs.slots.resize_with(25, || None);
        let id = s.entity.add_client(c);
        let ward = crate::spell_effects::tests::spell(250, 0, 5, 100, false);
        s.spells.insert_for_test(ward.clone());
        let mob = s.spell_mob(id).unwrap();
        s.land_spell(id, id, &mob, &ward).await;
        let held = |s: &Server| {
            s.entity.clients[&id]
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 250)
        };
        assert!(held(&s));
        s.rez_restore_vitals(id, 1).await;
        assert!(!held(&s), "the buffs faded");
    }

    /// client_process.cpp:1070: the sickness rez (a fifth of the hit points) is the spell's effect
    /// description number, 82 under `Character:UseResurrectionSickness` and 39067 always; any other
    /// leaves a twentieth. Before, every spell with a Revive effect was the sickness kind, and 39067
    /// was not with the rule off.
    #[tokio::test]
    async fn the_sickness_rez_goes_by_the_effect_description_number() {
        for (rule, desc, hp) in [
            (true, 82, 200),
            (false, 82, 50),
            (false, 39067, 200),
            (true, 0, 50),
        ] {
            let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
            s.rules
                .set("Character:UseResurrectionSickness", &rule.to_string());
            let mut rez = crate::spell_effects::tests::spell(391, 81, 0, 0, true);
            rez.extra.ints.effect_desc_num = desc;
            s.spells.insert_for_test(rez);
            s.entity.clients.get_mut(&c).unwrap().max_hp = 1000;
            s.rez_restore_vitals(c, 391).await;
            assert_eq!(s.entity.clients[&c].mob.current_hp, hp, "{rule} {desc}");
        }
    }

    /// client_process.cpp:1070-1110: a sickness the player carries is landed again only by a plain
    /// rez; Divine Resurrection (2738) fades it with the rest and restores what is left. Before,
    /// 2738 landed it again.
    #[tokio::test]
    async fn only_a_plain_rez_lands_a_carried_sickness_again() {
        for (rez, sick_after) in [(2738u16, false), (391, true)] {
            let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
            let sickness = s.rules.i("Character:ResurrectionSicknessSpellID") as u16;
            for id in [sickness, rez] {
                s.spells
                    .insert_for_test(crate::spell_effects::tests::spell(id, 0, 0, 100, false));
            }
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.max_hp = 1000;
            cl.buffs.slots.resize_with(25, || None);
            let mob = s.spell_mob(c).unwrap();
            let entry = s.spells.get(sickness).unwrap().clone();
            s.land_spell(c, c, &mob, &entry).await;
            let sick = |s: &Server| {
                let slots = &s.entity.clients[&c].buffs.slots;
                slots.iter().flatten().any(|b| b.row.spell_id == sickness)
            };
            assert!(sick(&s));
            s.rez_restore_vitals(c, rez).await;
            assert_eq!(sick(&s), sick_after, "rez {rez}");
        }
    }

    /// client_process.cpp:1088-1097: Divine Resurrection fades the buffs first and restores after, so
    /// a carried buff that lowers the maximum does not leave the player short of the full hit points.
    #[tokio::test]
    async fn divine_resurrection_restores_the_hit_points_of_the_faded_player() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        // SE_TotalHP (69), -500 while it lasts
        let curse = crate::spell_effects::tests::spell(250, 69, -500, 100, false);
        let rez = crate::spell_effects::tests::spell(2738, 0, 0, 0, true);
        for sp in [&curse, &rez] {
            s.spells.insert_for_test(sp.clone());
        }
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.buffs.slots.resize_with(25, || None);
        cl.calc_max_values(&s.combat_data, &s.rules);
        let full = cl.max_hp;
        let mob = s.spell_mob(c).unwrap();
        s.land_spell(c, c, &mob, &curse).await;
        assert!(s.entity.clients[&c].max_hp < full, "the curse lowers it");
        s.rez_restore_vitals(c, 2738).await;
        let cl = &s.entity.clients[&c];
        assert_eq!((cl.max_hp, cl.hp()), (full, full));
    }

    #[tokio::test]
    async fn a_death_keeps_its_inventory_and_coin_writes_for_the_corpse() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1001;
        let inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        let cid = {
            let cl = s.cl(c).unwrap();
            cl.items.loaded = true;
            cl.items.inv.put_item(23, inst);
            cl.pp.platinum = 5;
            cl.character_id
        };
        let n0 = s.writer.submitted(cid);
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        assert_eq!(s.writer.submitted(cid), n0, "nothing queued on its own");
        assert_eq!(corpse.loot.coin.platinum, 5);
        let ds = corpse
            .player
            .as_ref()
            .unwrap()
            .death_save
            .as_ref()
            .expect("a death save");
        assert_eq!(ds.coin, [0; 8]);
        assert!(matches!(ds.inv[0], crate::inventory::InvOp::Slot(23, None)));
        assert!(matches!(
            ds.inv.last(),
            Some(crate::inventory::InvOp::Cursor(_))
        ));
    }

    /// `Corpse::Summon` and the drag call `GMMove(x, y, z)`, whose heading is 0.01 unless given (mob.h:734): the
    /// differential run (DIFF_DEATH.md) read 0.01 in a dragged corpse's row where this zone kept the heading.
    /// `Client::DragCorpses` runs from `Handle_OP_ClientUpdate` (client_packet.cpp:4937), not every tick: a client the
    /// server moved (the destination coordinates of a zone line are in the client before it leaves) did not pull the corpse
    /// it drags to a point of the other zone (the differential run, DIFF_ZONING.md).
    #[tokio::test]
    async fn a_dragged_corpse_follows_a_position_update_and_not_a_move_by_the_server() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        let at = s.entity.corpses[&id].position;
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .dragged_corpses
            .push(("a corpse".into(), id));
        // moved by the server, as DoZoneSuccess sets the destination: nothing was sent by the client
        s.entity.clients.get_mut(&c).unwrap().position = [at[0] + 900.0, at[1] + 900.0, at[2], 0.0];
        s.client_process(c).await;
        assert_eq!(
            s.entity.corpses[&id].position[..2],
            at[..2],
            "the corpse stays"
        );
        // the position update of the client (`drag_after_update`, after `handle_client_update`) brings it along, to where
        // the client was before the update
        let before = [at[0] + 100.0, at[1] + 100.0, at[2], 0.0];
        s.entity.clients.get_mut(&c).unwrap().drag_corpses_from = Some(before);
        s.drag_after_update(c).await;
        assert_ne!(
            s.entity.corpses[&id].position[..2],
            at[..2],
            "the corpse follows"
        );
    }

    /// `Corpse::FillSpawnStruct` is `Mob::FillSpawnStruct` of the corpse: none of the player's GM, anonymous or AFK flags, title or
    /// surname, and it sinks in water (flymode 3). Before, the corpse was the player's own spawn with a few fields changed.
    #[tokio::test]
    async fn a_player_corpse_carries_nothing_of_the_players_own_spawn() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let cl = s.cl(c).unwrap();
        cl.pp.gm = 1;
        cl.pp.anon = 1;
        cl.is_afk = true;
        cl.lastname = b"Surname".to_vec();
        cl.pp.title[0] = b'T' as _;
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let sp = corpse.spawn.spawn;
        assert_eq!((sp.gm, sp.anon, sp.afk, sp.flymode), (0, 0, 0, 3));
        assert_eq!((sp.lastName[0], sp.title[0]), (0, 0));
        assert_eq!((sp.targetable_with_hotkey, sp.untargetable), (1, 1));
    }

    /// `Corpse::FillSpawnStruct` does not set `show_name` (only a client's and an NPC's own spawn do): no name over the corpse.
    #[tokio::test]
    async fn a_player_corpse_does_not_show_its_name() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&c).unwrap().position = [1.0, 2.0, 3.0, 0.0];
        assert_eq!(
            s.entity.clients[&c]
                .fill_spawn_struct(false)
                .spawn
                .show_name,
            1,
            "the player's own spawn shows it"
        );
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        assert_eq!(corpse.spawn.spawn.show_name, 0);
        let (run, walk) = (corpse.spawn.spawn.runspeed, corpse.spawn.spawn.walkspeed);
        assert_eq!((run, walk), (0.0, 0.0));
    }

    #[tokio::test]
    async fn a_corpse_that_is_summoned_or_dragged_turns_to_heading_point_zero_one() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        s.entity.corpses.get_mut(&id).unwrap().position[3] = 321.0;
        s.gm_move_corpse(id, [5.0, 6.0, 7.0]);
        assert_eq!(s.entity.corpses[&id].position, [5.0, 6.0, 7.0, 0.01]);
        // the GM command that fixes a corpse's z gives its own heading
        s.gm_move_corpse_to(id, [5.0, 6.0, 8.0, 99.0]);
        assert_eq!(s.entity.corpses[&id].position, [5.0, 6.0, 8.0, 99.0]);
    }

    /// corpse.cpp:2036: the resurrection that completes (`ServerOP_RezzPlayer` with OP_RezzComplete) ends with `Save()`.
    /// Before, the row kept the experience to give back until the corpse was removed: the differential run
    /// (DIFF_DEATH.md) read 450000 where the C++ had 0.
    #[tokio::test]
    async fn a_completed_resurrection_has_the_corpse_saved_with_no_experience_left() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let corpse = s
            .make_player_corpse(c, 90, 450_000, 0)
            .await
            .expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        {
            let p = s
                .entity
                .corpses
                .get_mut(&id)
                .unwrap()
                .player
                .as_mut()
                .unwrap();
            assert_eq!(p.rezzed_exp, 450_000);
            p.db_id = 77;
        }
        let mut r: Resurrect_Struct = eq_rof2::pod::zeroed();
        r.spellid = 392;
        s.world_rezz_player(&rezz_player_packet(77, 0, OP_RezzComplete.0, &r));
        let p = s.entity.corpses[&id].player.as_ref().unwrap();
        assert!(p.rezzed && p.changed && p.save_now);
        assert_eq!(p.rezzed_exp, 0);
    }

    /// corpse.cpp:471: `DeleteItemInInventory(slot, 0, true, false)` for every item the corpse takes: the slot is empty
    /// then, so the client is told with an OP_MoveItem from the slot to nowhere (inventory.cpp:1022). The differential run
    /// (DIFF_DEATH.md) counted seven of them in the C++ and none in this zone.
    #[tokio::test]
    async fn a_corpse_takes_the_items_from_the_client_with_a_move_to_nowhere_each() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        for slot in [13i16, 23] {
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            d.ID = 1001 + slot as u32;
            let inst = crate::item_instance::ItemInstance::new(
                std::sync::Arc::new(d),
                1,
                &mut crate::item_instance::Serials::default(),
            );
            let cl = s.cl(c).unwrap();
            cl.items.loaded = true;
            cl.items.inv.put_item(slot, inst);
        }
        s.cl(c).unwrap().outbox.clear();
        s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let moves: Vec<Vec<u8>> = s.entity.clients[&c]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_MoveItem)
            .map(|(_, b)| b.clone())
            .collect();
        let want = |slot: u32| {
            let mut b = slot.to_le_bytes().to_vec();
            b.extend([0xFF; 8]);
            b
        };
        assert_eq!(moves, vec![want(13), want(23)]);
    }

    /// A corpse save that cannot get a connection leaves the death's writes for the next try: lost, the corpse
    /// would be written with the items while the character's own rows still hold them.
    #[tokio::test]
    async fn a_corpse_save_without_a_connection_keeps_the_death_save() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1001;
        let inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        {
            let cl = s.cl(c).unwrap();
            cl.items.loaded = true;
            cl.items.inv.put_item(23, inst);
        }
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        s.entity
            .corpses
            .get_mut(&id)
            .and_then(|c| c.player.as_mut())
            .unwrap()
            .changed = true;
        s.save_player_corpse(id).await;
        let p = s.entity.corpses[&id].player.as_ref().unwrap();
        assert!(p.death_save.is_some(), "the death save is kept");
        assert!(p.changed, "the corpse is still to be saved");
    }

    /// A new corpse whose owner left before it was written stays: taken out of the zone it is gone.
    #[tokio::test]
    async fn a_corpse_with_an_unwritten_death_is_not_moved_away() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let mut corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        // what save_player_corpse leaves behind then
        corpse.player.as_mut().unwrap().death_save = Some(DeathSave {
            inv: vec![],
            coin: [0; 8],
            client: c,
            session: Default::default(),
            time: 0,
            row: Default::default(),
        });
        corpse.player.as_mut().unwrap().changed = false;
        let id = s.add_player_corpse(corpse, None);
        s.zone.as_mut().unwrap().instance_id = 5;
        assert_eq!(s.move_player_corpses_to_graveyard(true).await, 0);
        assert!(s.entity.corpses.contains_key(&id));
    }

    /// A second death while the first corpse still waits to be written: each corpse gets its own item and
    /// coin, once.
    #[tokio::test]
    async fn a_second_death_while_the_first_corpse_waits_keeps_both_apart() {
        use mysql_async::prelude::Queryable;
        use std::sync::atomic::Ordering;
        let tables: &[(&str, &str)] = &[
            ("inventory", ""),
            ("character_currency", ""),
            ("character_corpses", ""),
            ("character_corpse_items", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let put = |item: u32| {
                format!(
                    "REPLACE INTO {} (character_id, slot_id, item_id, charges) VALUES (7, 23, {item}, 1)",
                    db.t("inventory")
                )
            };
            let mut admin = db.conn().await.unwrap();
            admin.query_drop(put(1001)).await.unwrap();
            let (through, faults) = crate::itest::db_through_proxy(&db).await;
            let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
            s.db = through.clone();
            s.writer = crate::writer::DbWriter::new(through);
            let item = |id: u32| {
                let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
                d.ID = id;
                crate::item_instance::ItemInstance::new(
                    std::sync::Arc::new(d),
                    1,
                    &mut crate::item_instance::Serials::default(),
                )
            };
            {
                let cl = s.cl(c).unwrap();
                cl.character_id = 7;
                cl.items.loaded = true;
                cl.items.inv.put_item(23, item(1001));
                cl.pp.platinum = 5;
            }
            faults.down.store(true, Ordering::SeqCst);
            // any waiting save tells the queue that the database is away
            s.writer
                .submit(8, |db| async move {
                    db.raw("SELECT 1").await;
                })
                .await;
            let _ = s.writer.hold_at(9, "test").await;
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                while s.writer.outage().is_none() {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            let die = async |s: &mut crate::Server| {
                let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
                let id = s.add_player_corpse(corpse, None);
                s.save_player_corpse(id).await;
                id
            };
            let first = die(&mut s).await;
            let later = put(1002);
            s.writer
                .submit(7, move |db| {
                    let later = later.clone();
                    async move {
                        db.raw(&later).await;
                    }
                })
                .await;
            s.cl(c).unwrap().items.inv.put_item(23, item(1002));
            let second = die(&mut s).await;
            faults.down.store(false, Ordering::SeqCst);
            s.writer.hold_all().await.unwrap();
            for id in [first, second] {
                s.save_player_corpse(id).await;
            }
            s.writer.hold_all().await.unwrap();
            let held: Vec<u32> = admin
                .query(format!("SELECT item_id FROM {}", db.t("inventory")))
                .await
                .unwrap();
            assert!(held.is_empty(), "the character kept {held:?}");
            let rows: Vec<(u32, u32)> = admin
                .query(format!(
                    "SELECT c.platinum, i.item_id FROM {} c JOIN {} i ON i.corpse_id = c.id ORDER BY c.id",
                    db.t("character_corpses"),
                    db.t("character_corpse_items")
                ))
                .await
                .unwrap();
            assert_eq!(rows, [(5, 1001), (0, 1002)]);
        })
        .await;
    }

    /// A death while the database is away: the corpse and what the death took wait in the owner's save
    /// queue, so an item picked up into an emptied slot afterwards is not deleted by them.
    #[tokio::test]
    async fn a_death_during_an_outage_does_not_delete_what_is_picked_up_later() {
        use mysql_async::prelude::Queryable;
        use std::sync::atomic::Ordering;
        let tables: &[(&str, &str)] = &[
            ("inventory", ""),
            ("character_currency", ""),
            ("character_corpses", ""),
            ("character_corpse_items", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let put = |item: u32| {
                format!(
                    "REPLACE INTO {} (character_id, slot_id, item_id, charges) VALUES (7, 23, {item}, 1)",
                    db.t("inventory")
                )
            };
            let mut admin = db.conn().await.unwrap();
            admin.query_drop(put(1001)).await.unwrap();
            let (through, faults) = crate::itest::db_through_proxy(&db).await;
            let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
            s.db = through.clone();
            s.writer = crate::writer::DbWriter::new(through);
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            d.ID = 1001;
            let inst = crate::item_instance::ItemInstance::new(
                std::sync::Arc::new(d),
                1,
                &mut crate::item_instance::Serials::default(),
            );
            {
                let cl = s.cl(c).unwrap();
                cl.character_id = 7;
                cl.items.loaded = true;
                cl.items.inv.put_item(23, inst);
            }
            faults.down.store(true, Ordering::SeqCst);
            // any waiting save tells the queue that the database is away
            s.writer
                .submit(8, |db| async move {
                    db.raw("SELECT 1").await;
                })
                .await;
            let _ = s.writer.hold_at(9, "test").await;
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                while s.writer.outage().is_none() {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
            let id = s.add_player_corpse(corpse, None);
            let player = |s: &mut crate::Server| {
                let p = s.entity.corpses.get_mut(&id).unwrap().player.as_mut().unwrap();
                p.changed = true;
            };
            player(&mut s);
            s.save_player_corpse(id).await;
            // nothing is looted from a corpse that is not written yet, its coin included
            s.make_loot_request_packets(c, id, &[0; 4]).await;
            assert_eq!(s.entity.corpses[&id].loot.being_looted_by, None);
            // then the owner picks something else up into the slot the death emptied
            let later = put(1002);
            s.writer
                .submit(7, move |db| {
                    let later = later.clone();
                    async move {
                        db.raw(&later).await;
                    }
                })
                .await;
            faults.down.store(false, Ordering::SeqCst);
            s.writer.hold_all().await.unwrap();
            player(&mut s);
            s.save_player_corpse(id).await;
            s.writer.hold_all().await.unwrap();
            let held: Vec<u32> = admin
                .query(format!("SELECT item_id FROM {}", db.t("inventory")))
                .await
                .unwrap();
            assert_eq!(held, [1002], "the new item stays");
            let rows: Vec<(u32, u32)> = admin
                .query(format!(
                    "SELECT c.id, i.item_id FROM {} c JOIN {} i ON i.corpse_id = c.id",
                    db.t("character_corpses"),
                    db.t("character_corpse_items")
                ))
                .await
                .unwrap();
            assert_eq!(rows.len(), 1, "one corpse with the item of the death");
            assert_eq!(rows[0].1, 1001);
            let p = s.entity.corpses[&id].player.as_ref().unwrap();
            assert_eq!(p.db_id, rows[0].0);
        })
        .await;
    }

    /// A new corpse the database refuses is made by a later corpse save, without deleting what the owner
    /// picked up meanwhile; until then nothing can be looted from it.
    #[tokio::test]
    async fn a_refused_new_corpse_is_made_by_a_later_save() {
        use mysql_async::prelude::Queryable;
        let tables: &[(&str, &str)] = &[
            ("inventory", ""),
            ("character_currency", ""),
            ("character_corpses", ""),
            ("character_corpse_items", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let inventory = db.t("inventory");
            let mut admin = db.conn().await.unwrap();
            let put = |item: u32| {
                format!("REPLACE INTO {inventory} (character_id, slot_id, item_id, charges) VALUES (7, 23, {item}, 1)")
            };
            admin.query_drop(put(1001)).await.unwrap();
            let corpses = db.t("character_corpses");
            admin
                .query_drop(format!(
                    "CREATE TRIGGER {corpses}_no BEFORE INSERT ON {corpses} FOR EACH ROW SIGNAL SQLSTATE '45000'"
                ))
                .await
                .unwrap();
            let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            d.ID = 1001;
            let mut serials = crate::item_instance::Serials::default();
            let old = crate::item_instance::ItemInstance::new(std::sync::Arc::new(d), 1, &mut serials);
            d.ID = 1002;
            let new = crate::item_instance::ItemInstance::new(std::sync::Arc::new(d), 1, &mut serials);
            {
                let cl = s.cl(c).unwrap();
                cl.character_id = 7;
                cl.items.loaded = true;
                cl.items.inv.put_item(23, old);
            }
            let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
            let id = s.add_player_corpse(corpse, None);
            // it died a while ago: the row says so, also when it is made late (a second death's row, tried in
            // the same second, must not be taken for this one)
            let died = now_secs() - 100;
            let p = s.entity.corpses.get_mut(&id).unwrap().player.as_mut().unwrap();
            p.changed = true;
            p.death_save.as_mut().unwrap().time = died;
            s.save_player_corpse(id).await;
            s.make_loot_request_packets(c, id, &[0; 4]).await;
            assert_eq!(s.entity.corpses[&id].loot.being_looted_by, None);
            // the owner picks something else up into the slot the death emptied
            s.cl(c).unwrap().items.inv.put_item(23, new);
            admin.query_drop(put(1002)).await.unwrap();
            admin
                .query_drop(format!("DROP TRIGGER {corpses}_no"))
                .await
                .unwrap();
            s.save_player_corpse(id).await;
            let held: Vec<u32> = admin
                .query(format!("SELECT item_id FROM {inventory}"))
                .await
                .unwrap();
            assert_eq!(held, [1002], "the new item stays");
            let rows: Vec<(u32, u32)> = admin
                .query(format!(
                    "SELECT c.id, i.item_id FROM {corpses} c JOIN {} i ON i.corpse_id = c.id",
                    db.t("character_corpse_items")
                ))
                .await
                .unwrap();
            assert_eq!(rows.len(), 1, "one corpse with the item of the death");
            assert_eq!(rows[0].1, 1001);
            let row = db.repo::<CharacterCorpses>().find_one(&mut admin, rows[0].0).await.unwrap();
            assert_eq!(row.time_of_death, died);
            assert_eq!(s.entity.corpses[&id].player.as_ref().unwrap().db_id, rows[0].0);
        })
        .await;
    }

    /// A corpse refused past the quick tries is written once the database is repaired: by the 10 minute
    /// timer, or by the last try of a zone that stops first.
    #[tokio::test]
    async fn a_given_up_corpse_is_written_after_a_repair() {
        use mysql_async::prelude::Queryable;
        let tables: &[(&str, &str)] = &[
            ("inventory", ""),
            ("character_currency", ""),
            ("character_corpses", ""),
            ("character_corpse_items", ""),
        ];
        for stops in [false, true] {
            crate::itest::with_scratch(tables, |db| async move {
                let (inventory, corpses) = (db.t("inventory"), db.t("character_corpses"));
                let mut admin = db.conn().await.unwrap();
                for q in [
                    format!("REPLACE INTO {inventory} (character_id, slot_id, item_id, charges) VALUES (7, 23, 1001, 1)"),
                    format!("CREATE TRIGGER {corpses}_no BEFORE INSERT ON {corpses} FOR EACH ROW SIGNAL SQLSTATE '45000'"),
                ] {
                    admin.query_drop(q).await.unwrap();
                }
                let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
                s.db = db.clone();
                s.writer = crate::writer::DbWriter::new(db.clone());
                let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
                d.ID = 1001;
                let mut serials = crate::item_instance::Serials::default();
                let item = crate::item_instance::ItemInstance::new(std::sync::Arc::new(d), 1, &mut serials);
                {
                    let cl = s.cl(c).unwrap();
                    cl.character_id = 7;
                    cl.items.loaded = true;
                    cl.items.inv.put_item(23, item);
                }
                let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
                let id = s.add_player_corpse(corpse, None);
                s.entity.corpses.get_mut(&id).unwrap().player.as_mut().unwrap().changed = true;
                for _ in 0..8 {
                    s.save_player_corpse(id).await;
                }
                admin
                    .query_drop(format!("DROP TRIGGER {corpses}_no"))
                    .await
                    .unwrap();
                if stops {
                    s.zone_shutdown(true).await;
                } else {
                    // the 10 minutes are over
                    let p = s.entity.corpses.get_mut(&id).unwrap().player.as_mut().unwrap();
                    assert_eq!(p.retry.duration(), 600_000);
                    assert!(p.retry.enabled());
                    let due = crate::timer::current_time64() + 600_001;
                    crate::timer::set_for_test64(due);
                    s.process_corpses().await;
                }
                let _ = s.writer.flush_all().await;
                let rows: Vec<u32> = admin
                    .query(format!("SELECT id FROM {corpses}"))
                    .await
                    .unwrap();
                assert_eq!(rows.len(), 1, "stops: {stops}");
                let held: Vec<u32> = admin
                    .query(format!("SELECT item_id FROM {inventory}"))
                    .await
                    .unwrap();
                assert!(held.is_empty(), "the death's writes were made: {held:?}");
            })
            .await;
        }
    }

    /// The stop's last try leaves a buried corpse alone: saved again it was a second, unburied copy.
    #[tokio::test]
    async fn a_buried_corpse_is_not_saved_again_when_the_zone_stops() {
        use mysql_async::prelude::Queryable;
        let tables: &[(&str, &str)] = &[
            ("inventory", ""),
            ("character_currency", ""),
            ("character_corpses", ""),
            ("character_corpse_items", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let corpses = db.t("character_corpses");
            let mut admin = db.conn().await.unwrap();
            let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.cl(c).unwrap().character_id = 7;
            let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
            let id = s.add_player_corpse(corpse, None);
            s.entity
                .corpses
                .get_mut(&id)
                .unwrap()
                .player
                .as_mut()
                .unwrap()
                .changed = true;
            s.save_player_corpse(id).await;
            // a later update the database refused
            s.entity
                .corpses
                .get_mut(&id)
                .unwrap()
                .player
                .as_mut()
                .unwrap()
                .changed = true;
            assert!(s.depop_player_corpse_cmd(id, true).await);
            s.zone_shutdown(true).await;
            let _ = s.writer.flush_all().await;
            let buried: Vec<u8> = admin
                .query(format!("SELECT is_buried FROM {corpses}"))
                .await
                .unwrap();
            assert_eq!(buried, [1]);
        })
        .await;
    }

    /// A second death in the same second as a stored corpse makes its own corpse (before, it was taken for
    /// the stored one, and what it took stayed with the character as well). A try whose COMMIT's reply was
    /// lost is found again, not made twice.
    #[tokio::test]
    async fn a_new_corpse_is_known_by_its_own_row() {
        use mysql_async::prelude::Queryable;
        let tables: &[(&str, &str)] = &[
            ("inventory", ""),
            ("character_currency", ""),
            ("character_corpses", ""),
            ("character_corpse_items", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let (inventory, corpses) = (db.t("inventory"), db.t("character_corpses"));
            let mut admin = db.conn().await.unwrap();
            for q in [
                format!("INSERT INTO {inventory} (character_id, slot_id, item_id) VALUES (7, 23, 1001)"),
                format!("INSERT INTO {corpses} (charid, time_of_death) VALUES (7, FROM_UNIXTIME(1700000000))"),
            ] {
                admin.query_drop(q).await.unwrap();
            }
            let row = db
                .repo::<CharacterCorpses>()
                .get_where(&mut admin, "`charid` = 7")
                .await
                .unwrap()
                .remove(0);
            let row = CharacterCorpses { id: 0, ..row };
            let death = DeathSave {
                inv: vec![crate::inventory::InvOp::Slot(23, None)],
                coin: [0; 8],
                client: 0,
                session: Default::default(),
                time: 1_700_000_000,
                row: Default::default(),
            };
            let (proxied, faults) = crate::itest::db_through_proxy(&db).await;
            faults
                .lose_commit_reply
                .store(true, std::sync::atomic::Ordering::SeqCst);
            assert!(write_new_corpse(&proxied, 7, &row, &[], &death).await.is_err());
            let made = write_new_corpse(&proxied, 7, &row, &[], &death).await.unwrap();
            let rows: Vec<u32> = admin
                .query(format!("SELECT id FROM {corpses} ORDER BY id"))
                .await
                .unwrap();
            assert_eq!(rows.len(), 2, "the stored one and this death's, once");
            assert_eq!(made, rows[1]);
            let held: Vec<u32> = admin
                .query(format!("SELECT item_id FROM {inventory}"))
                .await
                .unwrap();
            assert!(held.is_empty(), "the death's writes were made: {held:?}");
        })
        .await;
    }

    /// A new corpse the database keeps refusing (a lock wait timeout that does not end) is tried six times
    /// with growing pauses, then every 10 minutes
    #[tokio::test]
    async fn a_refused_new_corpse_is_retried_slowly_without_end() {
        let (mut s, _, _) = crate::spell_effects::tests::zone_fixture();
        let corpse = crate::death::Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(10, 0),
            player: Some(PlayerCorpseData::new(7, 1, b"Bob".to_vec(), 1000)),
        };
        let id = s.add_player_corpse(corpse, None);
        let mut death = DeathSave {
            inv: vec![],
            coin: [0; 8],
            client: 0,
            session: Default::default(),
            time: 0,
            row: Default::default(),
        };
        for tries in 1..=9 {
            let p = s
                .entity
                .corpses
                .get_mut(&id)
                .unwrap()
                .player
                .as_mut()
                .unwrap();
            p.retry.disable();
            // the queued job is over and made no row
            let job = (CharacterCorpses::default(), vec![], death);
            p.queued = Some((Default::default(), std::sync::Arc::new(job)));
            s.save_player_corpse(id).await;
            let p = s
                .entity
                .corpses
                .get_mut(&id)
                .unwrap()
                .player
                .as_mut()
                .unwrap();
            assert!(p.retry.enabled(), "try {tries}");
            assert_eq!(p.retry.duration() == 600_000, tries >= 7, "try {tries}");
            assert!(p.changed, "what saves it next still tries");
            death = p.death_save.take().unwrap();
        }
    }

    /// A refused corpse is written late with what its owner holds now, but only while that stay in the zone
    /// lasts: who left and came back has read the old rows again, also under the same entity id.
    #[tokio::test]
    async fn a_late_death_save_is_not_made_of_the_owners_next_session() {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let cl = s.cl(c).unwrap();
        cl.character_id = 7;
        let mut death = DeathSave {
            inv: vec![],
            coin: [0; 8],
            client: c,
            session: cl.session.clone(),
            time: 0,
            row: Default::default(),
        };
        assert!(s.death_as_it_stands(7, &mut death));
        s.cl(c).unwrap().session = Default::default();
        assert!(!s.death_as_it_stands(7, &mut death));
    }

    /// Corpse::GetEquipmentColor and UpdateEquipmentLight: a slot shows the saved tint only where its UseTint
    /// byte is set (else the item's colour); the corpse glows with its brightest worn item, a lit common item
    /// carried counts too, the ammo slot does not.
    #[tokio::test]
    async fn a_player_corpse_shows_tints_and_its_brightest_light() {
        use crate::item_data::{DbItems, ItemData};
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut src = DbItems::default();
        for (id, color, light) in [
            (1001, 0x00AA_BBCC, 0),
            (1002, 0x0011_2233, 0),
            (1003, 0, 2),
            (1004, 0, 8),
        ] {
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            d.Color = color;
            d.Light = light;
            src.insert(d);
        }
        s.items.source = Box::new(src);
        let mut loot = crate::corpse::CorpseLoot::empty(10, 0);
        for (id, slot) in [(1001, 17), (1002, 7), (1003, 2), (1004, invslot::slotAmmo)] {
            let mut li = LootItem::new(id);
            li.equip_slot = slot;
            loot.items.push(li);
        }
        let mut p = PlayerCorpseData::new(7, 1, b"Bob".to_vec(), 1000);
        // chest (material 1) tinted with UseTint; arms (material 2) saved without it
        p.tint[1] = 0x0102_0304;
        p.tint[2] = 0x0005_0607;
        let mut corpse = Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: Timer::new(600_000),
            loot,
            player: Some(p),
        };
        s.fill_corpse_equipment(&mut corpse);
        let t = corpse.spawn.spawn.equipment_tint;
        let c = |m: usize| {
            let slot = t.Slot[m];
            slot.Color
        };
        assert_eq!(c(1), 0x0102_0304);
        assert_eq!(c(2), 0x0011_2233, "no UseTint: the item's colour");
        assert_eq!(c(0), 0, "no item: no colour");
        let light = corpse.spawn.spawn.light;
        assert_eq!(light, 2, "the ammo's brighter light does not count");
    }

    /// `/consent raid` names the consenter's raid (the C++ sends `GetRaid()->GetID()`), `deny` names none.
    #[tokio::test]
    async fn raid_consent_carries_the_raid_id() {
        use crate::servertalk::LinkEvent;
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        let name = String::from_utf8_lossy(&s.cl(client).unwrap().name).into_owned();
        let mut r = crate::raids::Raid::new(9, &name);
        r.members.push(crate::raids::RaidMember {
            name: name.clone(),
            ..Default::default()
        });
        s.raids.raids.insert(9, r);
        let mut now = 10_000;
        let mut sent = |s: &mut Server, deny: bool| {
            // past the consent throttle
            now += 60_000;
            crate::timer::set_for_test(now);
            s.consent_corpses(client, "raid", deny);
            let f = rx.try_recv().unwrap();
            let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
            assert_eq!(op, OP_CONSENT);
            (b[167], u32::from_le_bytes(b[168..172].try_into().unwrap()))
        };
        assert_eq!(sent(&mut s, false), (consent::RAID, 9));
        assert_eq!(sent(&mut s, true), (consent::RAID, 0));
    }

    /// Looting a corpse's worn chest piece tells everybody the corpse's chest now shows what is left
    /// there: a second chest piece, then nothing (Corpse::RemoveItem's SendWearChange). Before, the corpse
    /// kept showing the looted armor.
    /// The hero's forge model of what is left goes with it (Mob::GetHerosForgeModel: model 12 in the chest is
    /// 1201), in the wear change and the corpse's spawn. Before, a corpse never showed a hero's forge model.
    #[tokio::test]
    async fn a_looted_worn_item_changes_the_corpse_look() {
        use crate::item_data::{DbItems, ItemData};
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        let cid = s.entity.add_client(c);
        let mut src = DbItems::default();
        for (id, material) in [(1001, 5), (1002, 9)] {
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            d.Material = material;
            d.HerosForgeModel = if id == 1002 { 12 } else { 0 };
            src.insert(d);
        }
        s.items.source = Box::new(src);
        let mut loot = crate::corpse::CorpseLoot::empty(10, 0);
        for id in [1001, 1002] {
            let mut li = crate::loot::LootItem::new(id);
            li.equip_slot = 17;
            loot.items.push(li);
        }
        s.entity.corpses.insert(
            50,
            crate::death::Corpse {
                position: [0.0; 4],
                spawn: crate::pod::zeroed(),
                decay: crate::timer::Timer::new(600_000),
                loot,
                player: None,
            },
        );
        let mut seen = vec![];
        for _ in 0..2 {
            s.entity.corpses.get_mut(&50).unwrap().loot.items.remove(0);
            s.corpse_slot_wear_change(50, 17);
            let c = s.entity.clients.get_mut(&cid).unwrap();
            let (_, b) = c
                .outbox
                .drain(..)
                .rfind(|(op, _)| *op == eq_rof2::ops::OP_WearChange)
                .unwrap();
            let w: eq_rof2::structs::emu::WearChange_Struct = eq_rof2::pod::read(&b).unwrap();
            let spawn_model = s.entity.corpses[&50].spawn.spawn.equipment.Slot[1].HerosForgeModel;
            seen.push((
                w.spawn_id,
                w.wear_slot_id,
                w.material,
                w.hero_forge_model,
                spawn_model,
            ));
        }
        assert_eq!(seen, vec![(50, 1, 9, 1201, 1201), (50, 1, 0, 0, 0)]);
    }

    #[test]
    fn level_exp_mod_scales_the_death_loss_and_a_missing_entry_zeroes_it() {
        let r = rules();
        assert_eq!(
            death_exp_loss(20, 5_000_000, 0, &r, false, Some(0.5)),
            133_333
        );
        assert_eq!(
            death_exp_loss(20, 5_000_000, 0, &r, false, Some(2.0)),
            533_332
        );
        assert_eq!(death_exp_loss(20, 5_000_000, 0, &r, false, Some(0.0)), 0);
    }

    #[test]
    fn level_based_loss_is_level_times_level_over_18_times_12000() {
        // level 20: 20 * (20 / 18.0) * 12000 = 266666
        assert_eq!(
            death_exp_loss(20, 5_000_000, 0, &rules(), false, None),
            266_666
        );
    }

    #[test]
    fn no_loss_below_the_level_rule_or_when_a_client_killed_you() {
        assert_eq!(death_exp_loss(9, 1_000, 0, &rules(), false, None), 0);
        assert_eq!(death_exp_loss(30, 1_000_000, 0, &rules(), true, None), 0);
    }

    #[test]
    fn multiplier_rule_takes_a_percent_of_the_experience() {
        let mut r = rules();
        r.set("Character:UseDeathExpLossMult", "true");
        // multiplier 3 = 3.5%
        assert_eq!(death_exp_loss(30, 1_000_000, 0, &r, false, None), 35_000);
        r.set("Character:DeathExpLossMultiplier", "11");
        assert_eq!(death_exp_loss(30, 1_000_000, 0, &r, false, None), 35_000);
        r.set("Character:DeathExpLossMultiplier", "10");
        assert_eq!(death_exp_loss(30, 1_000_000, 0, &r, false, None), 110_000);
    }

    #[test]
    fn keep_level_stops_the_loss_at_the_level_floor() {
        let mut r = rules();
        r.set("Character:DeathKeepLevel", "true");
        assert_eq!(
            death_exp_loss(20, 5_000_000, 4_999_000, &r, false, None),
            1_000
        );
        assert_eq!(death_exp_loss(20, 5_000_000, 5_000_000, &r, false, None), 0);
    }

    #[test]
    fn rez_returns_a_percent_of_the_corpse_experience() {
        assert_eq!(rez_exp_restore(10_000, 50), 5_000);
        assert_eq!(rez_exp_restore(10_050, 90), 9_000); // the C++ divides by 100 first
        assert_eq!(rez_exp_restore(10_000, 100), 10_000);
        assert_eq!(rez_exp_restore(0, 100), 0);
        assert_eq!(rez_exp_restore(10_000, 0), 0);
        assert_eq!(rez_exp_restore(10_000, 150), 0);
    }

    #[test]
    fn consent_by_name_guild_and_group() {
        let mut p = PlayerCorpseData::new(1, 1, b"Owner".to_vec(), 1000);
        assert!(!p.is_consented(b"Friend", 0, 0, 0));
        p.add_consent_name("Friend");
        p.add_consent_name("friend");
        assert_eq!(p.consent_names.len(), 1);
        assert!(p.is_consented(b"FRIEND", 0, 0, 0));
        p.remove_consent_name("friend");
        assert!(!p.is_consented(b"Friend", 0, 0, 0));
        p.consent_guild = 7;
        p.consent_group = 3;
        assert!(p.is_consented(b"x", 7, 0, 0));
        assert!(p.is_consented(b"x", 0, 3, 0));
        assert!(!p.is_consented(b"x", 8, 4, 0));
    }

    #[test]
    fn corpse_name_follows_the_entity_id() {
        assert_eq!(corpse_entity_name(b"Bob", 12), b"Bob's corpse12");
        assert_eq!(corpse_entity_name(b"Bob7", 12), b"Bob's corpse12");
    }

    #[test]
    fn rez_timer_runs_while_the_owner_is_online_and_expires_the_corpse() {
        let mut p = PlayerCorpseData::new(1, 1, b"Owner".to_vec(), 1000);
        p.owner_online = true;
        p.set_rez_timer(600_000, 10_800_000, true);
        assert!(p.rez_timer.enabled());
        assert_eq!(p.remaining_rez_time, 10_800_000);
        // a duel death gets the short window
        // the numbers character_corpses.killed_by holds
        assert_eq!((killed_by::NPC, killed_by::DUEL, killed_by::PVP), (0, 1, 2));
        p.killed_by = killed_by::DUEL;
        p.set_rez_timer(600_000, 10_800_000, true);
        assert_eq!(p.remaining_rez_time, 600_000);
        // an offline owner pauses it
        p.owner_online = false;
        p.set_rez_timer(600_000, 10_800_000, false);
        assert!(!p.rez_timer.enabled());
        // a 0 ms window ends it at once
        p.owner_online = true;
        p.set_rez_timer(0, 0, true);
        assert!(!p.rezzable && p.rezzed && p.rezzed_exp == 0);
    }
}
