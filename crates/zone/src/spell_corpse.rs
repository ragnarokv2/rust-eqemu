//! The corpse spell effects of `Mob::SpellEffect`: SE_Revive 81 and SE_SummonToCorpse 332 (a spell that lands on a
//! player corpse: `Corpse::CastRezz`), SE_SummonCorpse 91, SE_SummonCorpseZone 388, SE_SummonAndResAllCorpses 338,
//! SE_LocateCorpse 77 (`Client::LocateCorpse`), plus `Client::SummonAllCorpses` / `SummonAndRezzAllCorpses`.
//! Kept C++ quirks: SummonCorpse checks that the target is a member of the target's own group (always true), so
//! it summons the corpse of any client the caster has targeted; a non-client target is "target player not found"
//! (upstream casts it blindly). The raid forms of the group checks are ported (the caster's raid group).
//! Not ported: LocateCorpse sends the client its target command but does not make the corpse the server-side target.

use crate::Server;
use crate::pod;
use crate::servertalk::*;
use crate::spell_data::SpellData;
use eq_db_repos::tables::character_corpses::CharacterCorpses;
use eq_rof2::ops::*;

pub(crate) const SE_SENSE_DEAD: i32 = 52;
pub(crate) const SE_SENSE_SUMMONED: i32 = 53;
pub(crate) const SE_SENSE_ANIMALS: i32 = 54;
pub(crate) const SE_SENTINEL: i32 = 76;
pub(crate) const SE_LOCATE_CORPSE: i32 = 77;
pub(crate) const SE_REVIVE: i32 = 81;
pub(crate) const SE_SUMMON_CORPSE: i32 = 91;
pub(crate) const SE_SUMMON_TO_CORPSE: i32 = 332;
pub(crate) const SE_SUMMON_AND_RES_ALL_CORPSES: i32 = 338;
pub(crate) const SE_SUMMON_CORPSE_ZONE: i32 = 388;

const LIGHT_BLUE: u32 = 4;
const YELLOW: u32 = 15;
const RED: u32 = 13;
const SPELLS: u32 = 264;
const SPELL_FAILURE: u32 = 289;
const TARGET_NOT_FOUND: u32 = 101;
const SUMMON_ONLY_GROUP_CORPSE: u32 = 215;
const CORPSE_CANT_SENSE: u32 = 262;
const SUMMONING_CORPSE: u32 = 429;
const SUMMONING_CORPSE_OTHER: u32 = 430;
const SUMMONING_CORPSE_ZONE: u32 = 596;
const SPELL_LEVEL_REQ: u32 = 1226;
const SENSE_CORPSE_DIRECTION: u32 = 1563;
const SENSE_CORPSE_NOT_NAME: u32 = 12446;
const SENSE_CORPSE_NONE: u32 = 12447;
const SENSE_UNDEAD: u32 = 12471;
const SENSE_ANIMAL: u32 = 12472;
const SENSE_SUMMONED: u32 = 12473;
const SENSE_NOTHING: u32 = 12474;
const SENTINEL_TRIG_YOU: u32 = 6724;
const SENTINEL_TRIG_OTHER: u32 = 6725;

impl Server {
    /// A player corpse a revive spell is aimed at (the cast path accepts it as a target).
    pub(crate) fn rez_target(&self, aim: u16, spell: &SpellData) -> bool {
        self.entity
            .corpses
            .get(&aim)
            .is_some_and(|c| c.player.is_some())
            && spell
                .formula
                .effect_id
                .iter()
                .any(|&e| e == SE_REVIVE || e == SE_SUMMON_TO_CORPSE)
    }

    /// `SpellEffect` on a corpse: Revive and SummonToCorpse call `Corpse::CastRezz`; the rest do nothing to a corpse.
    pub(crate) async fn corpse_land(&mut self, caster: u16, corpse: u16, entry: &SpellData) {
        for &e in &entry.formula.effect_id {
            if e == SE_REVIVE || e == SE_SUMMON_TO_CORPSE {
                Box::pin(self.cast_rezz(caster, corpse, entry.id)).await;
            }
        }
    }

    /// `EntityList::GetCorpseByOwner`: the first player corpse of the character.
    pub(crate) fn corpse_by_owner(&self, char_id: u32) -> Option<u16> {
        self.entity
            .corpses
            .iter()
            .find(|(_, c)| c.player.as_ref().is_some_and(|p| p.character_id == char_id))
            .map(|(&id, _)| id)
    }

    /// `Corpse::Summon(client, spell = true, true)`: the corpse comes to the client, no consent needed.
    pub(crate) async fn summon_corpse_by_spell(&mut self, id: u16, corpse: u16) {
        let Some(pos) = self.entity.clients.get(&id).map(|c| c.position) else {
            return;
        };
        self.gm_move_corpse(corpse, [pos[0], pos[1], pos[2]]);
        if let Some(p) = self
            .entity
            .corpses
            .get_mut(&corpse)
            .and_then(|c| c.player.as_mut())
        {
            p.changed = true;
        }
        self.save_player_corpse(corpse).await;
    }

    /// SE_SummonCorpse: `this` is the mob the spell landed on (`target`), `caster` casts it.
    pub(crate) async fn summon_corpse_effect(&mut self, caster: u16, target: u16, level: i64) {
        // can only summon corpses of clients
        if !self.entity.clients.contains_key(&target) {
            return;
        }
        let aimed = self
            .entity
            .clients
            .get(&target)
            .and_then(|c| c.combat.target);
        let tc = match aimed {
            Some(t) if self.entity.clients.contains_key(&t) => Some(t),
            Some(_) => None,
            None => Some(target),
        };
        let Some(tc) = tc else {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(LIGHT_BLUE, TARGET_NOT_FOUND);
            }
            return;
        };
        // a grouped target is a member of its own group; an ungrouped one must be in the caster's raid group
        // (the caster in a raid group below 11) or be the caster's own
        let grouped = self
            .groups
            .get_group_by_client_name(&String::from_utf8_lossy(&self.entity.clients[&tc].name))
            .is_some();
        let refused = !grouped && {
            let name = |id: u16| {
                self.entity
                    .clients
                    .get(&id)
                    .map(|c| eq_db_repos::latin1_decode(&c.name))
            };
            match (name(caster), name(tc)) {
                (Some(cn), Some(tn)) => match self.raids.by_member(&cn) {
                    Some(raid) => {
                        let gid = raid.group_of(&cn);
                        gid < 11 && raid.group_of(&tn) != gid
                    }
                    None => tc != target,
                },
                _ => tc != target,
            }
        };
        if refused {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message(RED, "Your target must be a group member for this spell.");
            }
            return;
        }
        let (tlevel, tchar) = {
            let c = &self.entity.clients[&tc];
            (i64::from(c.level), c.character_id)
        };
        if tlevel <= level {
            match self.corpse_by_owner(tchar) {
                Some(corpse) => {
                    let name = self.clean_name(tc);
                    let name = name.as_slice();
                    if let Some(c) = self.entity.clients.get_mut(&target) {
                        if tc == target {
                            c.message_string_args(LIGHT_BLUE, SUMMONING_CORPSE, &[name]);
                        } else {
                            c.message_string_args(LIGHT_BLUE, SUMMONING_CORPSE_OTHER, &[name]);
                        }
                    }
                    self.summon_corpse_by_spell(target, corpse).await;
                }
                None => {
                    if let Some(c) = self.entity.clients.get_mut(&target) {
                        c.message_string(LIGHT_BLUE, CORPSE_CANT_SENSE);
                    }
                }
            }
        } else if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string_args(
                SPELL_FAILURE,
                SPELL_LEVEL_REQ,
                &[level.to_string().as_bytes()],
            );
        }
    }

    /// ServerOP_DepopAllPlayersCorpses {CharacterID, ZoneID, InstanceID} (`EntityList::RemoveAllCorpsesByCharID`)
    /// and ServerOP_DepopPlayerCorpse {DBID, ZoneID, InstanceID} (`EntityList::RemoveCorpseByDBID`): another
    /// zone took the corpses, so the copies here go (a changed one is saved first, as ~Corpse does).
    pub(crate) fn world_depop_player_corpses(&mut self, op: u16, d: &[u8]) {
        if d.len() < 10 {
            return;
        }
        let key = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let zone = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        let inst = u16::from_le_bytes([d[8], d[9]]);
        if self
            .zone
            .as_ref()
            .is_none_or(|z| z.zone_id == zone && z.instance_id as u16 == inst)
        {
            return;
        }
        for c in self.entity.corpses.values_mut() {
            let Some(p) = &c.player else { continue };
            let hit = if op == OP_DEPOP_PLAYER_CORPSE {
                p.db_id == key
            } else {
                p.character_id == key
            };
            if hit {
                c.loot.depop = true;
            }
        }
    }

    /// `ZoneDatabase::SummonAllCharacterCorpses` with `Client::SummonAllCorpses`' world message and
    /// `EntityList::RemoveAllCorpsesByCharID`: every corpse of the character comes to `pos` in this zone,
    /// unburied. The number of corpses brought is returned. A corpse here is taken down only after its row
    /// has moved.
    pub(crate) async fn summon_all_corpses(&mut self, id: u16, pos: [f32; 4]) -> i32 {
        let Some(char_id) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return 0;
        };
        let Some((zone_id, instance_id)) = self.zone.as_ref().map(|z| (z.zone_id, z.instance_id))
        else {
            return 0;
        };
        // ServerDepopAllPlayersCorpses_Struct: CharacterID, ZoneID, InstanceID
        let mut b = char_id.to_le_bytes().to_vec();
        b.extend(zone_id.to_le_bytes());
        b.extend((instance_id as u16).to_le_bytes());
        b.extend([0u8; 2]);
        self.world.send(OP_DEPOP_ALL_PLAYERS_CORPSES, &b);
        let lagging = Box::pin(self.save_corpses_before_summon(char_id)).await;
        let db = self.db.clone();
        let Ok(mut conn) = db.conn().await else {
            return 0;
        };
        let mut rows = crate::db::ok(
            db.repo::<CharacterCorpses>()
                .get_where(&mut conn, &format!("`charid` = {char_id}"))
                .await,
            "SummonAllCharacterCorpses",
        );
        drop(conn);
        rows.retain(|r| {
            !lagging.rows.contains(&r.id) && !lagging.deaths.contains(&r.time_of_death)
        });
        // one with no row id yet may be among these rows: brought up again beside itself, it would be there
        // twice. shortcut: it stays down if that row's update then fails, until the row's zone boots again
        if !rows.is_empty() {
            let unnamed: Vec<u16> = self
                .entity
                .corpses
                .iter()
                .filter(|&(i, c)| {
                    !lagging.ids.contains(i)
                        && c.player.as_ref().is_some_and(|p| {
                            // a refused death save made no row: this corpse is all that holds it
                            p.character_id == char_id
                                && p.db_id == 0
                                && p.death_save.as_ref().is_none_or(|d| {
                                    d.row.load(std::sync::atomic::Ordering::SeqCst) != 0
                                })
                        })
                })
                .map(|(&i, _)| i)
                .collect();
            for corpse in unnamed {
                self.take_down_corpse(corpse);
            }
        }
        let mut count = 0;
        for mut cc in rows {
            (cc.zone_id, cc.instance_id) = (zone_id as i16, instance_id as u16);
            (cc.x, cc.y, cc.z, cc.heading) = (pos[0], pos[1], pos[2], pos[3]);
            (cc.is_buried, cc.was_at_graveyard) = (0, 0);
            let Some(mut corpse) = self.corpse_from_row(&cc).await else {
                continue;
            };
            // put up while its row still lies elsewhere, the corpse would come up there too
            let Ok(mut conn) = db.conn().await else {
                continue;
            };
            let moved = db
                .repo::<CharacterCorpses>()
                .update_one(&mut conn, &cc)
                .await;
            if crate::db::ok(moved.map(Some), "SummonAllCharacterCorpses").is_none() {
                continue;
            }
            drop(conn);
            let old = self
                .entity
                .corpses
                .iter()
                .find_map(|(&i, c)| (c.player.as_ref()?.db_id == cc.id).then_some(i));
            if let Some(old) = old {
                self.take_down_corpse(old);
            }
            corpse.decay =
                crate::timer::Timer::new(self.rules.i("Character:CorpseDecayTime").max(1) as u32);
            let cid = self.add_player_corpse(corpse, None);
            if let Some(c) = self.entity.corpses.get(&cid) {
                let spawn = c.spawn;
                self.entity
                    .queue_clients(None, false, OP_NewSpawn, pod::bytes(&spawn));
            }
            count += 1;
        }
        count
    }

    fn take_down_corpse(&mut self, corpse: u16) {
        let del = u32::from(corpse).to_le_bytes().to_vec();
        self.remove_entity(corpse, None);
        self.entity.queue_clients(None, false, OP_DeleteSpawn, &del);
    }

    /// `Client::SummonAndRezzAllCorpses` (SE_SummonAndResAllCorpses)
    pub(crate) async fn summon_and_rezz_all_corpses(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.pending_rezz_exp = -1;
        let (char_id, pos) = (c.character_id, c.position);
        let n = self.summon_all_corpses(id, pos).await;
        if n <= 0 {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(YELLOW, "You have no corpses to summnon.");
            }
            return;
        }
        let mine: Vec<u16> = self
            .entity
            .corpses
            .iter()
            .filter(|(_, c)| c.player.as_ref().is_some_and(|p| p.character_id == char_id))
            .map(|(&i, _)| i)
            .collect();
        let mut exp = 0i32;
        for corpse in mine {
            if let Some(p) = self
                .entity
                .corpses
                .get_mut(&corpse)
                .and_then(|c| c.player.as_mut())
            {
                exp += p.rezzed_exp as i32;
                p.rezzed = true;
                p.complete_resurrection(false);
            }
            self.save_player_corpse(corpse).await;
        }
        if exp > 0 {
            self.add_resurrection_exp(id, exp).await;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(
                YELLOW,
                "All your corpses have been summoned to your feet and have received a 100% resurrection.",
            );
        }
    }

    /// SE_SummonCorpseZone: `target` is the client the spell lands on.
    pub(crate) async fn summon_corpse_zone_effect(&mut self, caster: u16, target: u16) {
        let Some(tc) = self.entity.clients.get(&target) else {
            return;
        };
        let (char_id, pos, tname) = (tc.character_id, tc.position, self.clean_name_s(target));
        let tname_b = tname.clone().into_bytes();
        let group = self
            .groups
            .get_group_by_client_name(&String::from_utf8_lossy(&tc.name))
            .map(|g| g.members.iter().map(|m| m.name.clone()).collect::<Vec<_>>());
        let caster_name = self
            .entity
            .clients
            .get(&caster)
            .map(|c| String::from_utf8_lossy(&c.name).to_string());
        let not_group = match &group {
            Some(members) => {
                caster_name
                    .as_ref()
                    .is_none_or(|n| !members.iter().any(|m| m.eq_ignore_ascii_case(n)))
                    && caster != target
            }
            // the caster in a raid group (1 to 11) must have the target in it
            None => {
                let name = |id: u16| {
                    self.entity
                        .clients
                        .get(&id)
                        .map(|c| eq_db_repos::latin1_decode(&c.name))
                };
                match (caster_name.as_deref(), name(target)) {
                    (Some(cn), Some(tn)) => match self.raids.by_member(cn) {
                        Some(raid) => {
                            let gid = raid.group_of(cn);
                            gid > 0 && gid < 12 && raid.group_of(&tn) != gid
                        }
                        None => caster != target,
                    },
                    _ => caster != target,
                }
            }
        };
        if not_group {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(RED, SUMMON_ONLY_GROUP_CORPSE);
            }
            return;
        }
        let db = self.db.clone();
        let count = match db.conn().await {
            Ok(mut conn) => crate::db::ok(
                db.repo::<CharacterCorpses>()
                    .get_where(&mut conn, &format!("`charid` = {char_id}"))
                    .await,
                "CountCharacterCorpses",
            )
            .len(),
            Err(_) => 0,
        };
        if count == 0 {
            if caster == target {
                if let Some(c) = self.entity.clients.get_mut(&target) {
                    c.message(YELLOW, "You have no corpses to summon.");
                }
            } else if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message(YELLOW, &format!("{tname} has no corpses to summon."));
            }
            return;
        }
        if caster == target {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message(SPELLS, "Summoning your corpses.");
            }
        } else if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string_args(SPELLS, SUMMONING_CORPSE_ZONE, &[tname_b.as_slice()]);
        }
        self.summon_all_corpses(target, pos).await;
    }

    /// The end of `LocateCorpse` and the Sense effects: face `at`, send the target command for `target` and
    /// the new heading to everyone (`SentPositionPacket(.., true)`).
    fn face_and_target(&mut self, id: u16, at: [f32; 4], target: u16) {
        let tt = self.mob_target(target);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // Mob::SetTarget from the server: EntityList::UpdateHoTT tells those who target the caster, not the caster, so
        // what refresh_hott would send it counts as already held
        c.combat.target = Some(target);
        c.hott = tt;
        let pos = c.position;
        c.position[3] = eq_map::position::calculate_heading_angle_between_positions(
            pos[0], pos[1], at[0], at[1],
        );
        c.queue(OP_TargetCommand, u32::from(target).to_le_bytes().to_vec());
        // Mob::SentPositionPacket
        // SentPositionPacket(.., true): the new heading goes to everyone, the caster too
        use crate::client::{float_to_eq10, float_to_eq12, float_to_eq19};
        let mut u: crate::structs::emu::PlayerPositionUpdateServer_Struct = pod::zeroed();
        let p = self.entity.clients[&id].position;
        u.spawn_id = id;
        u.set_x_pos(float_to_eq19(p[0]));
        u.set_y_pos(float_to_eq19(p[1]));
        u.set_z_pos(float_to_eq19(p[2]));
        u.set_heading(float_to_eq12(p[3]));
        u.set_delta_heading(float_to_eq10(0.0));
        self.entity
            .queue_clients(None, false, OP_ClientUpdate, pod::bytes(&u));
        self.raid_target_changed(id);
    }

    /// SE_SenseDead 52, SE_SenseSummoned 53, SE_SenseAnimals 54: face the closest NPC of the body type.
    pub(crate) fn sense_effect(&mut self, target: u16, effect: i32) {
        let Some(me) = self.entity.clients.get(&target) else {
            return;
        };
        let pos = me.position;
        let (body, msg) = match effect {
            SE_SENSE_SUMMONED => (24, SENSE_SUMMONED),
            SE_SENSE_ANIMALS => (21, SENSE_ANIMAL),
            _ => (3, SENSE_UNDEAD),
        };
        let mut best: Option<(u16, f32, [f32; 4])> = None;
        for (&id, n) in &self.entity.npcs {
            // client pets are not sensed
            if n.bodytype != body || n.pet.as_ref().is_some_and(|p| p.owner != 0) {
                continue;
            }
            let d = (n.position[1] - pos[1]).powi(2) + (n.position[0] - pos[0]).powi(2);
            if best.is_none_or(|(_, bd, _)| d < bd) {
                best = Some((id, d, n.position));
            }
        }
        let Some(c) = self.entity.clients.get_mut(&target) else {
            return;
        };
        match best {
            Some((id, _, at)) => {
                c.message_string(SPELLS, msg);
                self.face_and_target(target, at, id);
            }
            None => c.message_string(RED, SENSE_NOTHING),
        }
    }

    /// SE_Sentinel: the message to the caster that the sentinel went off (it does nothing else upstream).
    pub(crate) fn sentinel_effect(&mut self, caster: u16, target: u16) {
        if caster == target {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(SPELLS, SENTINEL_TRIG_YOU);
            }
        } else {
            let name = self.clean_name(target);
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string_args(SPELLS, SENTINEL_TRIG_OTHER, &[name.as_slice()]);
            }
        }
    }

    /// `Client::LocateCorpse` (SE_LocateCorpse): face and target the closest corpse (of the target's name).
    pub(crate) fn locate_corpse(&mut self, id: u16) {
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let (pos, target) = (me.position, me.combat.target);
        let name: Option<String> = target.map(|t| self.clean_name_s(t));
        let owner = |c: &crate::death::Corpse| -> String {
            match &c.player {
                Some(p) => String::from_utf8_lossy(&p.owner).to_string(),
                None => String::from_utf8_lossy(&pod::cstr(&c.spawn.spawn.name)).to_string(),
            }
        };
        let mut best: Option<(u16, f32, [f32; 4])> = None;
        for (&cid, c) in &self.entity.corpses {
            if name
                .as_ref()
                .is_some_and(|n| !owner(c).eq_ignore_ascii_case(n))
            {
                continue;
            }
            let d = (c.position[1] - pos[1]).powi(2) + (c.position[0] - pos[0]).powi(2);
            if best.is_none_or(|(_, bd, _)| d < bd) {
                best = Some((cid, d, c.position));
            }
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let Some((cid, _, cpos)) = best else {
            if target.is_none() {
                c.message_string(RED, SENSE_CORPSE_NONE);
            } else {
                c.message_string(RED, SENSE_CORPSE_NOT_NAME);
            }
            return;
        };
        c.message_string(SPELLS, SENSE_CORPSE_DIRECTION);
        self.face_and_target(id, cpos, cid);
    }
}

impl Server {
    pub(crate) fn clean_name_s(&self, id: u16) -> String {
        String::from_utf8_lossy(&self.clean_name(id)).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpse::CorpseLoot;
    use crate::death::Corpse;
    use crate::player_corpse::PlayerCorpseData;
    use crate::spell_effects::tests::{spell, zone_fixture};
    use crate::timer::Timer;

    fn corpse_of(s: &mut Server, char_id: u32, at: [f32; 4]) -> u16 {
        s.add_player_corpse(
            Corpse {
                position: at,
                spawn: pod::zeroed(),
                decay: Timer::new(600_000),
                loot: CorpseLoot::empty(10, 0),
                player: Some(PlayerCorpseData::new(char_id, 1, b"Bob".to_vec(), 1000)),
            },
            None,
        )
    }

    /// World's depop messages: the corpses of the character (or the one row) go, unless the sender is this zone.
    #[test]
    fn world_depop_messages_drop_the_corpses_another_zone_took() {
        let (mut s, _, _) = zone_fixture();
        let (a, b, other) = (
            corpse_of(&mut s, 7, [0.0; 4]),
            corpse_of(&mut s, 7, [0.0; 4]),
            corpse_of(&mut s, 8, [0.0; 4]),
        );
        s.entity
            .corpses
            .get_mut(&other)
            .unwrap()
            .player
            .as_mut()
            .unwrap()
            .db_id = 55;
        let msg = |key: u32, zone: u32| {
            let mut b = key.to_le_bytes().to_vec();
            b.extend(zone.to_le_bytes());
            b.extend([0u8; 4]);
            b
        };
        let depop = |s: &Server, id: u16| s.entity.corpses[&id].loot.depop;
        let here = s.zone.as_ref().unwrap().zone_id;
        s.world_depop_player_corpses(OP_DEPOP_ALL_PLAYERS_CORPSES, &msg(7, here));
        assert!(!depop(&s, a), "the sender zone keeps its corpses");
        s.world_depop_player_corpses(OP_DEPOP_ALL_PLAYERS_CORPSES, &msg(7, here + 1));
        assert!(depop(&s, a) && depop(&s, b) && !depop(&s, other));
        s.world_depop_player_corpses(OP_DEPOP_PLAYER_CORPSE, &msg(55, here + 1));
        assert!(depop(&s, other));
    }

    /// A revive spell takes a player corpse as its target and lands on it; another spell does not.
    #[test]
    fn a_revive_spell_aims_at_a_player_corpse() {
        let (mut s, caster, _) = zone_fixture();
        let corpse = corpse_of(&mut s, 7, [3.0, 3.0, 0.0, 0.0]);
        let mut rez = spell(910, SE_REVIVE, 90, 0, false);
        rez.formula.target_type = 15;
        rez.range = 100.0;
        assert!(s.rez_target(corpse, &rez));
        assert_eq!(s.spell_target_list(caster, corpse, &rez), vec![corpse]);
        let mut call = spell(911, SE_SUMMON_TO_CORPSE, 0, 0, false);
        call.formula.target_type = 15;
        assert!(s.rez_target(corpse, &call));
        let heal = spell(912, 0, 10, 0, false);
        assert!(!s.rez_target(corpse, &heal));
        assert!(!s.rez_target(caster, &rez), "a client is not a corpse");
    }

    /// An NPC caster's (a merc's, a bot's) cast lands on a corpse only when it is a revive or summon-to-corpse
    /// spell; any other spell aimed at a corpse aborts before the mana is spent.
    #[tokio::test]
    async fn an_npc_cast_at_a_corpse_finishes_only_for_a_revive_spell() {
        let (mut s, _, caster) = zone_fixture();
        let corpse = corpse_of(&mut s, 7, [3.0, 3.0, 0.0, 0.0]);
        let mut rez = spell(910, SE_REVIVE, 90, 0, false);
        rez.formula.target_type = 15;
        rez.range = 100.0;
        let heal = spell(912, 0, 10, 0, false);
        let mana_after = async |s: &mut Server, sp: &SpellData| {
            let n = s.entity.npcs.get_mut(&caster).unwrap();
            n.mob.mana = 100;
            n.mob.max_mana = 100;
            let mut cast =
                crate::spells::Cast::npc(std::sync::Arc::new(sp.clone()), corpse, 1000, 0, 0);
            cast.mana = 30;
            n.mob.casting.active = Some(cast);
            s.npc_finish_cast(caster).await;
            s.entity.npcs[&caster].mob.mana
        };
        assert_eq!(
            mana_after(&mut s, &heal).await,
            100,
            "aborted: no mana spent"
        );
        assert_eq!(mana_after(&mut s, &rez).await, 70, "the revive finished");
    }

    /// The answer to a summon-to-corpse spell leaves the corpse open to a resurrection; the answer to a
    /// revive marks it resurrected (WorldServer::HandleMessage, OP_RezzComplete).
    #[test]
    fn a_summon_to_the_corpse_does_not_use_up_the_resurrection() {
        let (mut s, _, _) = zone_fixture();
        let corpse = corpse_of(&mut s, 7, [3.0, 3.0, 0.0, 0.0]);
        s.entity
            .corpses
            .get_mut(&corpse)
            .unwrap()
            .player
            .as_mut()
            .unwrap()
            .db_id = 55;
        s.spells
            .insert_for_test(spell(910, SE_REVIVE, 90, 0, false));
        s.spells
            .insert_for_test(spell(911, SE_SUMMON_TO_CORPSE, 0, 0, false));
        let rezzed = |s: &Server| s.entity.corpses[&corpse].player.as_ref().unwrap().rezzed;
        let complete = |s: &mut Server, spell: u32| {
            let mut r: eq_rof2::structs::emu::Resurrect_Struct = eq_rof2::pod::zeroed();
            r.spellid = spell;
            s.world_rezz_player(&crate::player_corpse::rezz_player_packet(
                55,
                0,
                eq_rof2::ops::OP_RezzComplete.0,
                &r,
            ));
        };
        complete(&mut s, 911);
        assert!(
            !rezzed(&s),
            "summoned to the corpse: still to be resurrected"
        );
        complete(&mut s, 910);
        assert!(rezzed(&s));
    }

    /// The action of a spell reaches the clients in the target's list of close mobs (`QueueCloseClients(spelltar, ...)`)
    /// and a corpse has none (entity.cpp:2902 scans clients, NPCs and bots only): of a rez, the caster alone sees the
    /// actions, whoever stands by the corpse or by the caster.
    #[tokio::test]
    async fn the_action_of_a_rez_goes_to_the_caster_alone() {
        let (mut s, caster, _) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().client_state =
            crate::client::ClientState::Connected;
        s.entity.clients.get_mut(&caster).unwrap().position = [1.0, 1.0, 0.0, 0.0];
        let mut ids = vec![];
        for at in [[2.0, 2.0, 0.0, 0.0], [51.0, 50.0, 0.0, 0.0]] {
            let mut by = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            by.client_state = crate::client::ClientState::Connected;
            by.position = at;
            ids.push(s.entity.add_client(by));
        }
        let corpse = corpse_of(&mut s, 7, [50.0, 50.0, 0.0, 0.0]);
        let mut rez = spell(913, SE_REVIVE, 90, 0, false);
        rez.formula.target_type = 15;
        rez.range = 100.0;
        s.spell_finished(caster, corpse, &std::sync::Arc::new(rez))
            .await;
        let actions = |s: &Server, id: u16| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_Action)
                .count()
        };
        assert_eq!(actions(&s, caster), 2);
        assert_eq!(ids.iter().map(|&i| actions(&s, i)).sum::<usize>(), 0);
        let damages = |s: &Server| {
            s.entity
                .clients
                .values()
                .flat_map(|c| c.outbox.iter())
                .filter(|(op, _)| *op == eq_rof2::ops::OP_Damage)
                .count()
        };
        assert_eq!(
            damages(&s),
            0,
            "the empty damage line goes to nobody either"
        );
    }

    /// SE_SummonCorpse brings the target's corpse to the caster when the target's level is within the spell's.
    #[tokio::test]
    async fn summon_corpse_moves_the_corpse() {
        let (mut s, caster, _) = zone_fixture();
        let c = s.entity.clients.get_mut(&caster).unwrap();
        c.character_id = 7;
        c.position = [10.0, 20.0, 5.0, 0.0];
        let corpse = corpse_of(&mut s, 7, [300.0, 300.0, 0.0, 0.0]);
        // the level cap of the spell is under the target's level 10: nothing moves
        s.summon_corpse_effect(caster, caster, 5).await;
        assert_eq!(s.entity.corpses[&corpse].position[0], 300.0);
        s.summon_corpse_effect(caster, caster, 60).await;
        assert_eq!(s.entity.corpses[&corpse].position[..3], [10.0, 20.0, 5.0]);
    }

    /// SE_LocateCorpse faces the closest corpse; the Sense effects face the closest NPC of the body type. Both make it
    /// the caster's target (`Client::LocateCorpse`, `Mob::SpellEffect`) and the caster is told no OP_TargetHoTT
    /// (`EntityList::UpdateHoTT`). Before, a located corpse was not targeted, and a sensing caster who had itself
    /// targeted got a cleared target's target on the next tick.
    #[test]
    fn locate_and_sense_turn_the_caster() {
        let (mut s, caster, npc) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        let near = corpse_of(&mut s, 7, [0.0, 100.0, 0.0, 0.0]);
        corpse_of(&mut s, 8, [0.0, 500.0, 0.0, 0.0]);
        s.locate_corpse(caster);
        assert_eq!(s.entity.clients[&caster].combat.target, Some(near));
        // the caster targets itself, and was told so
        let c = s.entity.clients.get_mut(&caster).unwrap();
        c.combat.target = Some(caster);
        c.hott = Some(caster);
        c.outbox.clear();
        let want =
            eq_map::position::calculate_heading_angle_between_positions(0.0, 0.0, 0.0, 100.0);
        assert_eq!(s.entity.clients[&caster].position[3], want);
        // an undead NPC far to the east is sensed
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.bodytype = 3;
            n.position = [200.0, 0.0, 0.0, 0.0];
        }
        s.sense_effect(caster, SE_SENSE_DEAD);
        assert_eq!(s.entity.clients[&caster].combat.target, Some(npc));
        s.refresh_hott(caster);
        assert!(
            !s.entity.clients[&caster]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_TargetHoTT),
            "no OP_TargetHoTT"
        );
        let east =
            eq_map::position::calculate_heading_angle_between_positions(0.0, 0.0, 200.0, 0.0);
        assert_eq!(s.entity.clients[&caster].position[3], east);
        // no animal around: the target stays
        s.entity.clients.get_mut(&caster).unwrap().combat.target = None;
        s.sense_effect(caster, SE_SENSE_ANIMALS);
        assert_eq!(s.entity.clients[&caster].combat.target, None);
    }

    /// A client's rez spell cast at a corpse (`spell_finished`): the aim is the corpse, the landing reaches
    /// `Corpse::CastRezz`, which (without a database here) tells the caster the corpse cannot be rezzed.
    #[tokio::test]
    async fn a_rez_spell_cast_at_a_corpse_reaches_cast_rezz() {
        let (mut s, caster, _) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().position = [1.0, 1.0, 0.0, 0.0];
        let corpse = corpse_of(&mut s, 7, [3.0, 3.0, 0.0, 0.0]);
        let mut rez = spell(913, SE_REVIVE, 90, 0, false);
        rez.formula.target_type = 15;
        rez.range = 100.0;
        s.spell_finished(caster, corpse, &std::sync::Arc::new(rez))
            .await;
        let said = s.entity.clients[&caster]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(4).any(|w| w == 1379u32.to_le_bytes()));
        assert!(
            said,
            "REZZ_ALREADY_PENDING: the corpse row is not there to rez"
        );
    }

    /// SpellOnTarget is the same for a corpse as for any target: the cast action (effect_flag 0) goes to the caster
    /// before the effects and the success action (effect_flag 4) after them (spells.cpp:4013, 4673). The differential
    /// run (DIFF_DEATH.md): a cleric casting a resurrection saw two OP_Action from the C++ zone and none from this one.
    #[tokio::test]
    async fn a_rez_spell_cast_at_a_corpse_sends_the_cast_and_the_success_action() {
        let (mut s, caster, _) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().client_state =
            crate::client::ClientState::Connected;
        s.entity.clients.get_mut(&caster).unwrap().position = [1.0, 1.0, 0.0, 0.0];
        let corpse = corpse_of(&mut s, 7, [3.0, 3.0, 0.0, 0.0]);
        let mut rez = spell(913, SE_REVIVE, 90, 0, false);
        rez.formula.target_type = 15;
        rez.range = 100.0;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.spell_finished(caster, corpse, &std::sync::Arc::new(rez))
            .await;
        // Action_Struct: the effect flag is the byte at 0x28 + 0x10?: found by name instead of by offset
        let flags: Vec<u8> = s.entity.clients[&caster]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_Action)
            .map(|(_, b)| {
                let a: eq_rof2::structs::emu::Action_Struct = eq_rof2::pod::read(b).unwrap();
                assert_eq!((a.target, a.source), (corpse, caster));
                a.effect_flag
            })
            .collect();
        assert_eq!(flags, vec![0, 4]);
    }
}
