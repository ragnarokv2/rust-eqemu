//! zone/aura.cpp: auras and traps (`SE_PersistentEffect`, spell effect 351). An aura is an NPC the
//! caster owns: it follows the caster (or stays where it was made), spawns only for the clients it is
//! meant for, and casts its spell on whoever the aura type picks. `auras` is the data table, the
//! caster's `character_auras` rows bring its following auras back at the next zone-in.
//!
//! Port notes: the owner's two lists (`aura_mgr`, `trap_mgr`) are not kept on the owner but derived from
//! the aura NPCs (`AuraState::owner`, in creation order), so a destroyed aura leaves its owner's list at
//! once (`EntityList::RemoveAuraFromMobs`). `GetCloseMobList(distance)` is the whole zone here (the
//! distance it is given is squared, so above `Range:MobCloseScanDistance` upstream also walks `mob_list`).
//! Not ported: the quest calls ("TODO" upstream) and the
//! `Pathing` movement ("TODO" upstream).
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use eq_db_repos::tables::{auras::Auras, character_auras::CharacterAuras};
use eq_rof2::ops::*;

use crate::npc::{GRAVITY_FLYING, Npc};
use crate::raids::RAID_GROUPLESS;
use crate::timer::Timer;
use crate::{Server, log, pod};

pub const SE_PERSISTENT_EFFECT: i32 = 351;
const SE_INCREASE_TRAP_COUNT: i32 = 352;
const SE_ADDITIONAL_AURA: i32 = 353;

/// string_ids.h
const NO_MORE_TRAPS: u32 = 9002;
const NO_MORE_AURAS: u32 = 9160;
const SPELL_FAILURE: u32 = 289;
const CHAT_RED: u32 = 13;
const CHAT_YELLOW: u32 = 15;

/// `AuraType`
pub mod aura_type {
    pub const ON_ALL_FRIENDLIES: u8 = 0;
    pub const ON_ALL_GROUP_MEMBERS: u8 = 1;
    pub const ON_GROUP_MEMBERS_PETS: u8 = 2;
    pub const TOTEM: u8 = 3;
    pub const ENTER_TRAP: u8 = 4;
    pub const EXIT_TRAP: u8 = 5;
    pub const MAX: i32 = 7;
}
/// `AuraSpawns`
pub mod aura_spawns {
    pub const GROUP_MEMBERS: u8 = 0;
    pub const EVERYONE: u8 = 1;
    pub const NOONE: u8 = 2;
}
/// `AuraMovement`
pub mod aura_movement {
    pub const FOLLOW: u8 = 0;
    pub const STATIONARY: u8 = 1;
}

static SEQ: AtomicU64 = AtomicU64::new(1);

/// The next creation number (the order of an owner's list)
pub(crate) fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// The `Aura` part of an NPC.
#[derive(Debug)]
pub struct AuraState {
    pub owner: u16,
    /// the spell that made it (`aura_id`; -1 upstream for an aura that is not from a spell)
    pub aura_id: i32,
    /// the spell it casts
    pub spell_id: u16,
    /// the squared distance
    pub distance: f32,
    pub remove_timer: Timer,
    pub process_timer: Timer,
    pub cast_timer: Timer,
    pub movement_timer: Timer,
    pub kind: u8,
    pub spawn_type: u8,
    pub movement: u8,
    pub trap: bool,
    pub icon: i32,
    pub name: Vec<u8>,
    /// creation order: the order of the owner's list
    pub seq: u64,
    /// gone from the owner's list (`RemoveAura` / `RemoveAllAuras`)
    pub released: bool,
    pub casted_on: BTreeSet<u16>,
    pub spawned_for: BTreeSet<u16>,
}

impl AuraState {
    /// `Aura::AuraZones`: only auras that follow their caster are saved
    pub fn zones(&self) -> bool {
        self.movement == aura_movement::FOLLOW && self.aura_id > -1
    }
}

/// `squared 3D distance`
fn dist2(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    dx * dx + dy * dy + dz * dz
}

/// What the aura manager keeps and the window shows: `aura->GetCleanName()` (aura.cpp:992, 1007): '_' a space, letters
/// and '`' stay, an apostrophe or a digit goes ("Champion's_Aura12" is "Champions Aura").
pub(crate) fn aura_clean_name(npc_name: &[u8]) -> Vec<u8> {
    crate::chat::clean_mob_name(npc_name)
}

impl Server {
    fn aura_pos(&self, id: u16) -> Option<[f32; 4]> {
        self.entity
            .clients
            .get(&id)
            .map(|c| c.position)
            .or_else(|| self.entity.npcs.get(&id).map(|n| n.position))
    }

    /// `IsBuffSpell`
    pub(crate) fn is_buff_spell(&self, spell: u16) -> bool {
        self.spells
            .get(spell)
            .is_some_and(|s| s.formula.buff_duration != 0 || s.formula.buff_duration_formula != 0)
    }

    /// The owner's aura (or trap) NPCs in creation order: `aura_mgr` / `trap_mgr`.
    pub(crate) fn auras_of(&self, owner: u16, trap: bool) -> Vec<u16> {
        let mut v: Vec<(u64, u16)> = self
            .entity
            .npcs
            .iter()
            .filter_map(|(&id, n)| {
                let a = n.aura.as_ref()?;
                (a.owner == owner && a.trap == trap && !a.released).then_some((a.seq, id))
            })
            .collect();
        v.sort_unstable();
        v.into_iter().map(|(_, id)| id).collect()
    }

    /// `GetAuraSlots` / `GetTrapSlots` (1 + the AA, buff and worn effect bonuses)
    fn aura_slots(&self, owner: u16, trap: bool) -> usize {
        let want = if trap {
            SE_INCREASE_TRAP_COUNT
        } else {
            SE_ADDITIONAL_AURA
        };
        let extra: i32 = self
            .aa_rank_effects(owner)
            .iter()
            .filter(|e| e.effect_id == want)
            .map(|e| e.base_value)
            .sum();
        // the buffs' and the worn effects' (`spellbonuses`, `itembonuses`: the best value each)
        let spell = self.entity.mob_ref(owner).map_or(0, |m| {
            if trap {
                m.buffs.stats.trap_slots
            } else {
                m.buffs.stats.aura_slots
            }
        });
        let worn = self.entity.clients.get(&owner).map_or(0, |c| {
            c.vitals
                .worn_fx
                .iter()
                .filter(|f| f.id == want)
                .map(|f| f.value)
                .max()
                .unwrap_or(0)
        });
        (1 + extra + spell + worn).max(0) as usize
    }

    /// `Mob::CanSpawnAura`
    pub(crate) fn can_spawn_aura(&mut self, owner: u16, trap: bool) -> bool {
        let free = self.auras_of(owner, trap).len() < self.aura_slots(owner, trap);
        if !free && let Some(c) = self.cl(owner) {
            c.message_string(
                SPELL_FAILURE,
                if trap { NO_MORE_TRAPS } else { NO_MORE_AURAS },
            );
        }
        free
    }

    /// `ZoneDatabase::GetAuraEntry`
    async fn aura_entry(&self, spell_id: u16) -> Option<Auras> {
        let mut conn = self.db.conn().await.ok()?;
        let l = crate::db::ok(
            self.db
                .repo::<Auras>()
                .get_where(&mut conn, &format!("`type` = {spell_id}"))
                .await,
            "GetAuraEntry",
        );
        l.into_iter().next()
    }

    /// `Mob::MakeAura(spell_id)`
    pub(crate) async fn make_aura(&mut self, owner: u16, spell_id: u16) {
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return;
        };
        let Some(rec) = self.aura_entry(spell_id).await else {
            if let Some(c) = self.cl(owner) {
                c.message(
                    CHAT_RED,
                    &format!("Unable to find data for aura {}", spell.name),
                );
            }
            log!(
                Error,
                "Unable to find data for aura [{spell_id}], check auras table"
            );
            return;
        };
        let cast = u16::try_from(rec.spell_id)
            .ok()
            .and_then(|s| self.spells.get(s).cloned());
        let Some(cast) = cast else {
            if let Some(c) = self.cl(owner) {
                c.message(
                    CHAT_RED,
                    &format!(
                        "Casted spell ({}) is not valid for aura {}",
                        rec.spell_id, spell.name
                    ),
                );
            }
            log!(
                Error,
                "Casted spell ([{}]) is not valid for aura [{spell_id}], check auras table",
                rec.spell_id
            );
            return;
        };
        if rec.aura_type > aura_type::MAX {
            return;
        }
        let trap = matches!(
            rec.aura_type,
            x if x == i32::from(aura_type::EXIT_TRAP)
                || x == i32::from(aura_type::ENTER_TRAP)
                || x == i32::from(aura_type::TOTEM)
        );
        if !self.can_spawn_aura(owner, trap) {
            return;
        }
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let Some(zone) = self.zone.as_mut() else {
            return;
        };
        let mut table = std::mem::take(&mut zone.spawns.npctable);
        let base = self
            .db
            .load_npc_types_data(&mut table, rec.npc_type.max(0) as u32, None, disable_last)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable = table;
        }
        let Some(base) = base else {
            if let Some(c) = self.cl(owner) {
                c.message(
                    CHAT_RED,
                    &format!("Unable to load NPC data for aura {}", spell.teleport_zone),
                );
            }
            log!(
                Error,
                "Unable to load NPC data for aura [{}] (NPC ID [{}]), check auras and npc_types tables",
                spell.teleport_zone,
                rec.npc_type
            );
            return;
        };
        let Some(mut pos) = self.aura_pos(owner) else {
            return;
        };
        let mut t = (*base).clone();
        // strn0cpy(name, record.name, 64)
        t.name = rec.name.chars().take(63).collect();
        // a mob with no hit points is not a caster here (Fixed vs C++: an aura type with 0 hp would never cast)
        if t.max_hp <= 0 {
            t.max_hp = 1;
            t.current_hp = 1;
        }
        let (t, level_roll) = self.npc_roll_level(Arc::new(t));
        let mut npc = Npc::new(t, 0, pos, level_roll);
        // Aura::Aura builds an NPC, whose AI_Start gives it the `npc_spells_id` list of its type (mob_ai.cpp:494-495)
        self.npc_add_spells(&mut npc).await;
        if trap {
            // TryMoveAlong(5.0, 0.0, false): five units in front of the caster
            let a = f32::from(pos[3] as i16 & 0x1ff) * std::f32::consts::TAU / 512.0;
            let from = pos;
            pos = [
                pos[0] + 5.0 * a.sin(),
                pos[1] + 5.0 * a.cos(),
                pos[2],
                pos[3],
            ];
            // LineIntersectsZone: a wall in the way stops the trap where it is hit
            if let Some(map) = self.zone.as_ref().and_then(|z| z.spawns.map.as_ref()) {
                let mut hit = eq_map::Vec3::ZERO;
                if map.line_intersects_zone(
                    eq_map::Vec3::new(from[0], from[1], from[2]),
                    eq_map::Vec3::new(pos[0], pos[1], pos[2]),
                    0.0,
                    Some(&mut hit),
                ) {
                    pos = [hit.x, hit.y, hit.z, pos[3]];
                }
            }
            if let Some(zone) = self.zone.as_ref() {
                let sp = &zone.spawns;
                crate::movement::send_to(
                    sp.map.as_ref(),
                    sp.water.as_ref(),
                    &self.rules,
                    &mut npc,
                    eq_map::Vec3::new(pos[0], pos[1], pos[2]),
                );
            }
        }
        // GravityBehavior::Flying
        npc.flymode = GRAVITY_FLYING;
        let icon = if rec.icon == -1 {
            cast_icon(&spell)
        } else {
            rec.icon
        };
        let mut state = AuraState {
            owner,
            aura_id: i32::from(spell_id),
            spell_id: cast.id,
            distance: (rec.distance * rec.distance) as f32,
            remove_timer: Timer::new((rec.duration as u32).wrapping_mul(1000)),
            process_timer: Timer::new(1000),
            cast_timer: Timer::new((rec.cast_time as u32).wrapping_mul(1000)),
            movement_timer: Timer::new(1000),
            kind: if (0..aura_type::MAX).contains(&rec.aura_type) {
                rec.aura_type as u8
            } else {
                aura_type::ON_ALL_GROUP_MEMBERS
            },
            spawn_type: if (0..3).contains(&rec.spawn_type) {
                rec.spawn_type as u8
            } else {
                aura_spawns::GROUP_MEMBERS
            },
            movement: if (0..3).contains(&rec.movement) {
                rec.movement as u8
            } else {
                aura_movement::FOLLOW
            },
            trap,
            icon,
            name: vec![],
            seq: next_seq(),
            released: false,
            casted_on: BTreeSet::new(),
            spawned_for: BTreeSet::new(),
        };
        // we don't want the cast timer enabled yet
        state.cast_timer.disable();
        npc.aura = Some(Box::new(state));
        let id = self.add_npc(npc);
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let name = aura_clean_name(&n.name);
        if let Some(a) = n.aura.as_mut() {
            a.name = name.clone();
        }
        // AddAura: only a client's window hears of it (a trap is not sent)
        if !trap && self.entity.clients.contains_key(&owner) {
            let mut b = vec![0u8; 80];
            b[4..8].copy_from_slice(&1u32.to_le_bytes());
            let clean = &name;
            let l = clean.len().min(63);
            b[8..8 + l].copy_from_slice(&clean[..l]);
            b[72..76].copy_from_slice(&u32::from(id).to_le_bytes());
            b[76..80].copy_from_slice(&(icon as u32).to_le_bytes());
            if let Some(c) = self.cl(owner) {
                c.queue(OP_UpdateAura, b);
            }
        }
    }

    /// `Aura::Depop(skip_strip)`: the buffs it gave end unless it is a damage aura, and the NPC goes at its
    /// next process.
    fn depop_aura(&mut self, id: u16, skip_strip: bool) {
        let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) else {
            return;
        };
        let (spell, on) = (a.spell_id, std::mem::take(&mut a.casted_on));
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.p_depop = true;
        }
        if !skip_strip && self.is_buff_spell(spell) {
            for m in on {
                self.buff_fade_by_spell_and_caster(m, spell, id);
            }
        }
    }

    /// `Mob::BuffFadeBySpellIDAndCaster`
    pub(crate) fn buff_fade_by_spell_and_caster(&mut self, target: u16, spell: u16, caster: u16) {
        let Some(m) = self.entity.mob_ref(target) else {
            return;
        };
        let slots: Vec<usize> = m
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.as_ref()
                    .is_some_and(|b| b.row.spell_id == spell && b.caster == caster)
            })
            .map(|(i, _)| i)
            .collect();
        for slot in slots {
            self.fade_spell_buff(target, slot);
        }
    }

    /// `Mob::RemoveAura(spawn_id, skip_strip, expired)`
    pub(crate) fn remove_aura(
        &mut self,
        owner: u16,
        spawn_id: u16,
        skip_strip: bool,
        expired: bool,
    ) {
        for trap in [false, true] {
            if !self.auras_of(owner, trap).contains(&spawn_id) {
                continue;
            }
            let name = self
                .entity
                .npcs
                .get(&spawn_id)
                .and_then(|n| n.aura.as_ref())
                .map(|a| a.name.clone())
                .unwrap_or_default();
            self.depop_aura(spawn_id, skip_strip);
            if let Some(a) = self
                .entity
                .npcs
                .get_mut(&spawn_id)
                .and_then(|n| n.aura.as_mut())
            {
                a.released = true;
            }
            if expired && let Some(c) = self.cl(owner) {
                c.message(
                    CHAT_YELLOW,
                    &format!("{} has expired.", String::from_utf8_lossy(&name)),
                );
                if !trap {
                    // need to update the client UI too
                    let mut b = vec![0u8; 8];
                    b[0..4].copy_from_slice(&1u32.to_le_bytes());
                    b[4..8].copy_from_slice(&u32::from(spawn_id).to_le_bytes());
                    c.queue(OP_UpdateAura, b);
                }
            }
            return;
        }
    }

    /// `Mob::RemoveAllAuras` (camp or zone): the following auras are saved, the window is reset, all go.
    pub(crate) async fn remove_all_auras(&mut self, owner: u16) {
        if self.entity.clients.contains_key(&owner) {
            self.save_auras(owner).await;
            if let Some(c) = self.cl(owner) {
                c.queue(OP_UpdateAura, 2u32.to_le_bytes().to_vec());
            }
        }
        for trap in [false, true] {
            for id in self.auras_of(owner, trap) {
                self.depop_aura(id, false);
                if let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) {
                    a.released = true;
                }
            }
        }
    }

    /// `ZoneDatabase::SaveAuras`
    async fn save_auras(&mut self, owner: u16) {
        let Some(cid) = self.entity.clients.get(&owner).map(|c| c.character_id) else {
            return;
        };
        let rows: Vec<CharacterAuras> = self
            .auras_of(owner, false)
            .iter()
            .enumerate()
            .filter_map(|(slot, id)| {
                let a = self.entity.npcs.get(id)?.aura.as_ref()?;
                a.zones().then_some(CharacterAuras {
                    id: cid as i32,
                    slot: slot as i8,
                    spell_id: a.aura_id,
                })
            })
            .collect();
        let db = self.db.clone();
        crate::db::ok(
            async {
                let mut conn = db.conn().await?;
                db.repo::<CharacterAuras>()
                    .delete_one(&mut conn, cid as i32)
                    .await?;
                if rows.is_empty() {
                    Ok(0)
                } else {
                    db.repo::<CharacterAuras>()
                        .replace_many(&mut conn, &rows)
                        .await
                }
            }
            .await,
            "SaveAuras",
        );
    }

    /// `ZoneDatabase::LoadAuras`
    pub(crate) async fn load_auras(&mut self, owner: u16) {
        let Some(cid) = self.entity.clients.get(&owner).map(|c| c.character_id) else {
            return;
        };
        let db = self.db.clone();
        let rows = crate::db::ok(
            async {
                let mut conn = db.conn().await?;
                db.repo::<CharacterAuras>()
                    .get_where(&mut conn, &format!("`id` = {cid} ORDER BY `slot`"))
                    .await
            }
            .await,
            "LoadAuras",
        );
        for e in rows {
            if let Ok(s) = u16::try_from(e.spell_id) {
                self.make_aura(owner, s).await;
            }
        }
    }

    /// `Client::Handle_OP_RemoveTrap`: the client's id of a trap of its own.
    pub(crate) fn handle_remove_trap(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            log!(
                Debug,
                "Size mismatch in OP_RemoveTrap expected 4 got [{}]",
                d.len()
            );
            return;
        }
        let sid = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let mine = u16::try_from(sid)
            .ok()
            .filter(|s| self.auras_of(id, true).contains(s));
        match mine {
            Some(s) => self.remove_aura(id, s, false, false),
            None => {
                if let Some(c) = self.cl(id) {
                    c.message_string(SPELL_FAILURE, 3671);
                }
            }
        }
    }

    /// `Client::Handle_OP_UpdateAura`: the client closes an aura of its window (action 1); the packet goes
    /// back so the client is not confused.
    pub(crate) fn handle_update_aura(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            log!(
                Debug,
                "Size mismatch in OP_UpdateAura expected [8] got [{}]",
                d.len()
            );
            return;
        }
        if u32::from_le_bytes([d[0], d[1], d[2], d[3]]) != 1 {
            return;
        }
        let sid = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        if let Ok(s) = u16::try_from(sid) {
            self.remove_aura(id, s, false, false);
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_UpdateAura, d.to_vec());
        }
    }

    /// `Aura::ShouldISpawnFor(c)`
    fn aura_spawns_for(&self, aura: &AuraState, client: u16) -> bool {
        if aura.spawn_type == aura_spawns::NOONE {
            return false;
        }
        if aura.spawn_type == aura_spawns::EVERYONE || client == aura.owner {
            return true;
        }
        // pet auras: the pet's owner
        let owner = self.owner_or_self(aura.owner);
        if owner == client {
            return true;
        }
        if let Some(rid) = self.raid_of_client(owner) {
            let name = |id: u16| {
                self.entity
                    .clients
                    .get(&id)
                    .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            };
            let (Some(on), Some(cn)) = (name(owner), name(client)) else {
                return false;
            };
            let g = self
                .raids
                .raids
                .get(&rid)
                .map_or(RAID_GROUPLESS, |r| r.group_of(&on));
            if g == RAID_GROUPLESS {
                return false;
            }
            return self
                .raids
                .raids
                .get(&rid)
                .is_some_and(|r| r.member(&cn).is_some() && r.group_of(&cn) == g);
        }
        if let Some(g) = self.group_id_of_client(owner) {
            return self.group_zone_clients(g).contains(&client);
        }
        false
    }

    /// The client behind a pet or a swarm pet (0: none): `GetOwner()` / `GetSwarmOwner()`
    fn pet_or_swarm_owner(&self, id: u16) -> Option<u16> {
        let n = self.entity.npcs.get(&id)?;
        n.pet
            .as_ref()
            .map(|p| p.owner)
            .or_else(|| n.swarm.as_ref().map(|s| s.owner))
            .filter(|o| self.aura_pos(*o).is_some())
    }

    /// Is `mob` one a group aura of `owner`'s (a group or raid group, else the caster alone) is for?
    /// `pets_only`: the pets-of-the-group aura (never a client).
    fn aura_group_target(&self, owner: u16, mob: u16, pets_only: bool) -> bool {
        let is_client = self.entity.clients.contains_key(&mob);
        let beneficiary = self.pet_or_swarm_owner(mob);
        if is_client && pets_only {
            return false;
        }
        if !is_client && beneficiary.is_none() {
            return false;
        }
        // the client the mob counts as
        let who = if is_client {
            mob
        } else {
            beneficiary.unwrap_or(mob)
        };
        if who == owner {
            return true;
        }
        if let Some(rid) = self.raid_of_client(owner) {
            let name = |id: u16| {
                self.entity
                    .clients
                    .get(&id)
                    .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            };
            let (Some(on), Some(wn)) = (name(owner), name(who)) else {
                return false;
            };
            let Some(r) = self.raids.raids.get(&rid) else {
                return false;
            };
            let g = r.group_of(&on);
            return r.member(&wn).is_some() && g != RAID_GROUPLESS && r.group_of(&wn) == g;
        }
        if let Some(g) = self.group_id_of_client(owner) {
            return self.group_zone_clients(g).contains(&who);
        }
        // solo: the caster and its pets and swarm pets
        false
    }

    /// `Aura::ProcessSpawns`
    fn aura_process_spawns(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let Some(a) = n.aura.as_ref() else { return };
        let clients: Vec<u16> = self.entity.clients.keys().copied().collect();
        let mut spawn = vec![];
        let mut despawn = vec![];
        for c in clients {
            let spawned = a.spawned_for.contains(&c);
            let should = self.aura_spawns_for(a, c);
            if should && !spawned {
                spawn.push(c);
            } else if !should && spawned {
                despawn.push(c);
            }
        }
        if spawn.is_empty() && despawn.is_empty() {
            return;
        }
        let cross = self.rules.b("Character:AllowCrossClassTrainers");
        let mut ns = n.fill_spawn_struct(None, cross);
        crate::npc::class_last_name(&mut ns, &self.rules);
        let ns = pod::to_vec(&ns);
        for c in spawn {
            if let Some(cl) = self.cl(c) {
                cl.queue(OP_NewSpawn, ns.clone());
            }
            if let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) {
                a.spawned_for.insert(c);
            }
        }
        for c in despawn {
            let p = crate::structs::emu::DeleteSpawn_Struct {
                spawn_id: u32::from(id),
                Decay: 0,
            };
            if let Some(cl) = self.cl(c) {
                cl.queue(OP_DeleteSpawn, pod::bytes(&p).to_vec());
            }
            if let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) {
                a.spawned_for.remove(&c);
            }
        }
    }

    /// `Aura::Process` for every aura of the zone (the NPC loop skips them).
    pub(crate) async fn auras_tick(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .npcs
            .iter()
            // (a sleeping one is only removed when it depops)
            .filter(|(_, n)| n.aura.is_some() && (!n.asleep || n.p_depop))
            .map(|(&i, _)| i)
            .collect();
        for id in ids {
            self.aura_process(id).await;
        }
    }

    async fn aura_process(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        // Aura::Depop clears buffs
        if n.p_depop {
            self.remove_npc(id);
            return;
        }
        let Some(owner) = n.aura.as_ref().map(|a| a.owner) else {
            return;
        };
        let Some(owner_pos) = self.aura_pos(owner) else {
            self.depop_aura(id, false);
            return;
        };
        let n = self.entity.npcs.get_mut(&id).unwrap();
        let moved = n.position != owner_pos;
        let a = n.aura.as_mut().unwrap();
        if a.remove_timer.check() {
            self.remove_aura(owner, id, false, true);
            return;
        }
        if a.movement == aura_movement::FOLLOW && moved && a.movement_timer.check() {
            n.position = owner_pos;
            let u = pod::to_vec(&crate::zone_npcs::npc_position_update(n));
            let to: Vec<u16> = n
                .aura
                .as_ref()
                .unwrap()
                .spawned_for
                .iter()
                .copied()
                .collect();
            let mut gone = vec![];
            for c in to {
                match self.entity.clients.get_mut(&c) {
                    Some(cl) => cl.queue(OP_ClientUpdate, u.clone()),
                    None => gone.push(c),
                }
            }
            if let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) {
                for c in gone {
                    a.spawned_for.remove(&c);
                }
            }
        }
        let a = self
            .entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .aura
            .as_mut()
            .unwrap();
        if !a.process_timer.check() {
            return;
        }
        if a.spawn_type != aura_spawns::NOONE {
            self.aura_process_spawns(id);
        }
        self.aura_process_kind(id, owner).await;
    }

    /// `Aura::SpellFinished(spell, mob)`
    async fn aura_cast(&mut self, id: u16, target: u16) {
        let spell = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.aura.as_ref())
            .and_then(|a| self.spells.get(a.spell_id).cloned());
        let Some(s) = spell else { return };
        // SpellFinished(spell_id, mob): a single-target spell lands on the mob as it is (the aura is no side
        // of the fight); the area and group types go through the shared cast
        if crate::spell_targets::cast_action(s.formula.target_type, s.range)
            == crate::spell_targets::CastAction::Single
        {
            if let Some(m) = self.spell_mob_for(id, &s) {
                self.land_spell(id, target, &m, &s).await;
            }
        } else {
            self.spell_finished(id, target, &s).await;
        }
    }

    /// The type's own process (`process_func`).
    async fn aura_process_kind(&mut self, id: u16, owner: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let Some(a) = n.aura.as_ref() else { return };
        let (kind, dist, spell, my_pos) = (a.kind, a.distance, a.spell_id, n.position);
        let is_buff = self.is_buff_spell(spell);
        let mobs: Vec<u16> = self
            .entity
            .clients
            .keys()
            .chain(
                self.entity
                    .npcs
                    .iter()
                    .filter(|&(&i, n)| i != id && !n.p_depop && n.aura.is_none())
                    .map(|(i, _)| i),
            )
            .copied()
            .collect();
        match kind {
            aura_type::ON_ALL_FRIENDLIES
            | aura_type::ON_ALL_GROUP_MEMBERS
            | aura_type::ON_GROUP_MEMBERS_PETS => {
                let casted = self.entity.npcs[&id]
                    .aura
                    .as_ref()
                    .unwrap()
                    .casted_on
                    .clone();
                let group_owner = if kind == aura_type::ON_GROUP_MEMBERS_PETS {
                    self.owner_or_self(owner)
                } else {
                    owner
                };
                let mut add = vec![];
                let mut remove = vec![];
                for m in mobs {
                    let Some(p) = self.aura_pos(m) else { continue };
                    let near = dist2(&my_pos, &p) <= dist;
                    let valid = match kind {
                        aura_type::ON_ALL_FRIENDLIES => {
                            self.entity.clients.contains_key(&m)
                                || self
                                    .entity
                                    .npcs
                                    .get(&m)
                                    .and_then(|n| n.pet.as_ref())
                                    .is_some_and(|p| self.entity.clients.contains_key(&p.owner))
                        }
                        aura_type::ON_ALL_GROUP_MEMBERS => self.aura_group_member(owner, m),
                        _ => {
                            self.aura_group_target(group_owner, m, true)
                                || self.solo_pet(group_owner, m)
                        }
                    };
                    if casted.contains(&m) {
                        if !valid || !near {
                            remove.push(m);
                        }
                    } else if valid && near {
                        add.push(m);
                    }
                }
                for m in add {
                    if let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) {
                        a.casted_on.insert(m);
                    }
                    if is_buff {
                        self.aura_cast(id, m).await;
                    }
                }
                for m in remove {
                    // some auras cast instant spells so no need to remove
                    if is_buff {
                        self.buff_fade_by_spell_and_caster(m, spell, id);
                    }
                    if let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) {
                        a.casted_on.remove(&m);
                    }
                }
                self.aura_recast(id).await;
            }
            aura_type::TOTEM => {
                let casted = self.entity.npcs[&id]
                    .aura
                    .as_ref()
                    .unwrap()
                    .casted_on
                    .clone();
                let mut add = vec![];
                let mut remove = vec![];
                for m in mobs {
                    if m == owner || !self.attack_allowed(owner, m) {
                        continue;
                    }
                    let Some(p) = self.aura_pos(m) else { continue };
                    let near = dist2(&my_pos, &p) <= dist;
                    if casted.contains(&m) {
                        if !near {
                            remove.push(m);
                        }
                    } else if near {
                        add.push(m);
                    }
                }
                for m in add {
                    if let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) {
                        a.casted_on.insert(m);
                    }
                    self.aura_cast(id, m).await;
                }
                for m in remove {
                    if is_buff {
                        self.buff_fade_by_spell_and_caster(m, spell, id);
                    }
                    if let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) {
                        a.casted_on.remove(&m);
                    }
                }
                self.aura_recast(id).await;
            }
            aura_type::ENTER_TRAP => {
                for m in mobs {
                    let Some(p) = self.aura_pos(m) else { continue };
                    if m != owner && self.attack_allowed(owner, m) && dist2(&my_pos, &p) <= dist {
                        self.aura_cast(id, m).await;
                        // if we're a buff (ex. NEC) we don't want to strip
                        self.remove_aura(owner, id, false, false);
                        break;
                    }
                }
            }
            aura_type::EXIT_TRAP => {
                for m in mobs {
                    if m == owner || !self.attack_allowed(owner, m) {
                        continue;
                    }
                    let Some(p) = self.aura_pos(m) else { continue };
                    let near = dist2(&my_pos, &p) <= dist;
                    let seen = self.entity.npcs[&id]
                        .aura
                        .as_ref()
                        .unwrap()
                        .casted_on
                        .contains(&m);
                    if seen {
                        if !near {
                            self.aura_cast(id, m).await;
                            self.remove_aura(owner, id, false, false);
                            break;
                        }
                    } else if near
                        && let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut())
                    {
                        a.casted_on.insert(m);
                    }
                }
            }
            _ => {}
        }
    }

    /// `ProcessOnAllGroupMembers`' validity of one mob: the caster's group, raid group, or the caster alone.
    fn aura_group_member(&self, owner: u16, m: u16) -> bool {
        if self.raid_of_client(owner).is_some() || self.group_id_of_client(owner).is_some() {
            return self.aura_group_target(owner, m, false);
        }
        // solo: the caster, its pets and swarm pets
        m == owner || self.solo_pet(owner, m)
    }

    fn solo_pet(&self, owner: u16, m: u16) -> bool {
        self.raid_of_client(owner).is_none()
            && self.group_id_of_client(owner).is_none()
            && self.pet_or_swarm_owner(m) == Some(owner)
    }

    /// The recast of an aura that pulses (a druid's, a non-buff too) while it has somebody.
    async fn aura_recast(&mut self, id: u16) {
        let Some(a) = self.entity.npcs.get_mut(&id).and_then(|n| n.aura.as_mut()) else {
            return;
        };
        // a timer that was set and not yet enabled starts with the first one in range
        if a.cast_timer.duration() > 0 && !a.cast_timer.enabled() && !a.casted_on.is_empty() {
            let d = a.cast_timer.duration();
            a.cast_timer.start(d);
        }
        if !a.cast_timer.enabled() || !a.cast_timer.check() {
            return;
        }
        let on: Vec<u16> = a.casted_on.iter().copied().collect();
        for m in on {
            if self.aura_pos(m).is_some() {
                self.aura_cast(id, m).await;
            }
        }
    }
}

fn cast_icon(spell: &crate::spell_data::SpellData) -> i32 {
    spell.new_icon
}
