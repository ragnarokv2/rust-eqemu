//! Client opcodes the earlier gap audits left: `OP_HideCorpse` (/hidecorpse), `OP_ChangePetName`,
//! `OP_TradeSkillRecipeInspect` and `OP_TaskTimers` (client_packet.cpp, entity.cpp `HideCorpses`,
//! client.cpp `ChangePetName`, task_client_state.cpp `ListTaskTimers`) - upstream 1d9cb5c.
//!
//! Not ported: `OP_AggroMeterLockTarget` (the aggro meter), `OP_RemoveTrap` and `OP_UpdateAura` (auras).

use std::time::{Duration, Instant};

use eq_db_repos::tables::character_task_timers::CharacterTaskTimers;
use eq_db_repos::tables::tradeskill_recipe_entries::TradeskillRecipeEntries;
use eq_quest_lua::BucketScope;
use eq_rof2::ops::{OP_ChangePetName, OP_DeleteSpawn, OP_NewSpawn};
use eq_rof2::structs::emu::DeleteSpawn_Struct;

use crate::Server;
use crate::inventory::{chat_color, packet_type};
use crate::item_instance::ItemInstance;
use crate::pod;

/// `HideCorpseNone`, `HideCorpseAll`, `HideCorpseAllButGroup`, `HideCorpseLooted`, `HideCorpseNPC` (client.h)
pub(crate) const HIDE_CORPSE_NONE: u8 = 0;
pub(crate) const HIDE_CORPSE_ALL: u8 = 1;
pub(crate) const HIDE_CORPSE_ALL_BUT_GROUP: u8 = 2;
pub(crate) const HIDE_CORPSE_LOOTED: u8 = 3;
pub(crate) const HIDE_CORPSE_NPC: u8 = 5;

/// `ChangeNameResponse` (eq_packet_structs.h)
const NAME_DENIED: i32 = 0;
const NAME_ACCEPTED: i32 = 1;
const NAME_INELIGIBLE: i32 = -4;

/// The data bucket a quest sets to allow one pet rename (`Client::GrantPetNameChange`)
const PET_NAME_BUCKET: &str = "PetNameChangesAllowed";

/// `TaskStr::REPLAY_TIMER_REMAINING`, `TaskStr::NO_REPLAY_TIMERS` (common/tasks.h)
const REPLAY_TIMER_REMAINING: u32 = 8987;
const NO_REPLAY_TIMERS: u32 = 8989;

/// The days, hours and minutes of a task timer, as upstream prints them
pub(crate) fn timer_parts(seconds: i64) -> [String; 3] {
    [
        (seconds / 86400).to_string(),
        ((seconds / 3600) % 24).to_string(),
        ((seconds / 60) % 60).to_string(),
    ]
}

impl Server {
    /// Handle_OP_HideCorpse: HideCorpse_Struct {Action u32, unknown u32}. The client sends the mode it
    /// wants; the "looted" mode is the client's own business.
    pub(crate) fn handle_hide_corpse(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let action = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as u8;
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let current = c.hide_corpse_mode;
        if action == HIDE_CORPSE_LOOTED
            || (current == HIDE_CORPSE_NONE && action == HIDE_CORPSE_NONE)
        {
            return;
        }
        self.hide_corpses(id, current, action);
        if let Some(c) = self.cl(id) {
            c.hide_corpse_mode = action;
        }
    }

    /// EntityList::HideCorpses: no mode sends every corpse again; the other modes take away the
    /// corpses of others (all of them, the NPC ones, or all but those of the group).
    fn hide_corpses(&mut self, id: u16, current: u8, mut new: u8) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (cid, name) = (c.character_id, eq_db_repos::latin1_decode(&c.name));
        let mut out: Vec<(eq_rof2::EmuOp, Vec<u8>)> = vec![];
        if new == HIDE_CORPSE_NONE {
            // EntityList::SendZoneCorpses
            for corpse in self.entity.corpses.values() {
                out.push((OP_NewSpawn, pod::to_vec(&corpse.spawn)));
            }
        } else {
            let group = self.groups.get_group_by_client_name(&name);
            if new == HIDE_CORPSE_ALL_BUT_GROUP && group.is_none() {
                new = HIDE_CORPSE_ALL;
            }
            for (&sid, corpse) in &self.entity.corpses {
                let owner_char = corpse.player.as_ref().map_or(0, |p| p.character_id);
                if owner_char == cid {
                    continue;
                }
                let despawn = eq_rof2::pod::bytes(&DeleteSpawn_Struct {
                    spawn_id: u32::from(sid),
                    Decay: 0,
                })
                .to_vec();
                if new == HIDE_CORPSE_ALL || (new == HIDE_CORPSE_NPC && !corpse.is_player()) {
                    out.push((OP_DeleteSpawn, despawn));
                } else if new == HIDE_CORPSE_ALL_BUT_GROUP {
                    // GetOwnerName: the owner of a player corpse; an NPC corpse is nobody's
                    let in_group = corpse.player.as_ref().is_some_and(|p| {
                        group.is_some_and(|g| g.has_member(&eq_db_repos::latin1_decode(&p.owner)))
                    });
                    if !in_group {
                        out.push((OP_DeleteSpawn, despawn));
                    } else if current == HIDE_CORPSE_ALL {
                        out.push((OP_NewSpawn, pod::to_vec(&corpse.spawn)));
                    }
                }
            }
        }
        if let Some(c) = self.cl(id) {
            for (op, p) in out {
                c.queue_connected(op, p);
            }
        }
    }

    /// Handle_OP_TradeSkillRecipeInspect: TradeSkillRecipeInspect_Struct {recipe_id u32, padding[17]}.
    /// The first item the recipe makes, as an item link window.
    pub(crate) async fn handle_tradeskill_recipe_inspect(&mut self, id: u16, d: &[u8]) {
        if d.len() != 72 {
            return;
        }
        let recipe_id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let rows: Vec<TradeskillRecipeEntries> = {
            let Ok(mut conn) = self.db.conn().await else {
                return;
            };
            crate::db::ok(
                self.db
                    .repo::<TradeskillRecipeEntries>()
                    .get_where(
                        &mut conn,
                        &format!(
                            "`recipe_id` = {recipe_id} AND `componentcount` = 0 AND `successcount` > 0 ORDER BY `id` ASC LIMIT 1"
                        ),
                    )
                    .await,
                "TradeSkillRecipeInspect",
            )
        };
        let Some(row) = rows.first() else {
            return;
        };
        let item_id = row.item_id as u32;
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        let inst = ItemInstance::create_base(item, 0, &mut self.items.serials);
        self.send_item_packet(id, 0, &inst, packet_type::VIEW_LINK);
    }

    /// Client::IsPetNameChangeAllowed: the rule, or the bucket a quest sets for one rename
    pub(crate) async fn pet_name_change_allowed(&self, id: u16) -> bool {
        if self.rules.b("Pets:AlwaysAllowPetRename") {
            return true;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let scope = BucketScope {
            character_id: c.character_id,
            ..Default::default()
        };
        !crate::data_bucket::bucket_get(&self.db, &scope, PET_NAME_BUCKET)
            .await
            .is_empty()
    }

    /// Client::ChangePetName: the name is checked like a character's, kept in `character_pet_name`
    /// (the next pet gets it too) and given to the pet that is up. The rename allowance is used up.
    pub(crate) async fn change_pet_name(&mut self, id: u16, new: &str) -> bool {
        if new.is_empty() || !self.pet_name_change_allowed(id).await {
            return false;
        }
        let Some(pet) = self.pet_of(id) else {
            return false;
        };
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return false;
        };
        if self
            .entity
            .npcs
            .get(&pet)
            .is_none_or(|n| n.name == new.as_bytes())
        {
            return false;
        }
        if !self.check_name_filter(new, false).await || self.is_name_used(new).await {
            return false;
        }
        let _ = self
            .db
            .raw_ok(&format!(
                "REPLACE INTO {} (`character_id`, `name`) VALUES ({cid}, '{}')",
                self.db.t("character_pet_name"),
                eq_db_repos::escape(new)
            ))
            .await;
        self.quest_temp_name(pet, Some(new.to_string()));
        // Client::ClearPetNameChange
        let scope = BucketScope {
            character_id: cid,
            ..Default::default()
        };
        crate::data_bucket::bucket_delete(&self.db, &scope, PET_NAME_BUCKET).await;
        true
    }

    /// Handle_OP_ChangePetName: ChangePetName_Struct {new_pet_name[64], pet_owner_name[64],
    /// response_code i32}, sent back with the answer.
    pub(crate) async fn handle_change_pet_name(&mut self, id: u16, d: &[u8]) {
        if d.len() != 132 {
            return;
        }
        let end = d[..64].iter().position(|b| *b == 0).unwrap_or(64);
        let name = eq_db_repos::latin1_decode(&d[..end]);
        let code = if !self.pet_name_change_allowed(id).await {
            NAME_INELIGIBLE
        } else if self.change_pet_name(id, &name).await {
            NAME_ACCEPTED
        } else {
            NAME_DENIED
        };
        let mut out = d.to_vec();
        out[128..132].copy_from_slice(&code.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_ChangePetName, out);
        }
    }

    /// Handle_OP_TaskTimers (ClientTaskState::ListTaskTimers): the replay and request timers of the
    /// character that have not run out, one line each. Answered once a second at most.
    pub(crate) async fn handle_task_timers(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let now = Instant::now();
        if c.task_timers_asked
            .is_some_and(|t| now.duration_since(t) < Duration::from_secs(1))
        {
            c.message(chat_color::WHITE, "Sending messages too fast");
            return;
        }
        c.task_timers_asked = Some(now);
        let cid = c.character_id;
        let rows: Vec<CharacterTaskTimers> = {
            let Ok(mut conn) = self.db.conn().await else {
                return;
            };
            crate::db::ok(
                self.db
                    .repo::<CharacterTaskTimers>()
                    .get_where(
                        &mut conn,
                        &format!("character_id = {cid} AND expire_time > NOW()"),
                    )
                    .await,
                "ListTaskTimers",
            )
        };
        let unix = crate::unix_now();
        let lines: Vec<(i32, String, [String; 3])> = rows
            .iter()
            .filter_map(|r| {
                let task = self.tasks.get_task(r.task_id)?;
                Some((
                    r.timer_type,
                    task.title.clone(),
                    timer_parts(r.expire_time - unix),
                ))
            })
            .collect();
        let Some(c) = self.cl(id) else { return };
        for (kind, title, [d, h, m]) in &lines {
            if *kind == 0 {
                // TaskTimerType::Replay
                c.message_string_args(
                    chat_color::YELLOW,
                    REPLAY_TIMER_REMAINING,
                    &[title.as_bytes(), d.as_bytes(), h.as_bytes(), m.as_bytes()],
                );
            } else {
                c.message(
                    chat_color::YELLOW,
                    &format!("'{title}' request timer:  {d}d:{h}h:{m}m remaining."),
                );
            }
        }
        if rows.is_empty() {
            c.message_string(chat_color::YELLOW, NO_REPLAY_TIMERS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest;
    use crate::player_corpse::PlayerCorpseData;

    fn client(s: &mut Server, name: &str, cid: u32) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.character_id = cid;
        let id = s.entity.add_client(c);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        id
    }

    /// A corpse in the zone: an NPC's, or the player corpse of `owner`
    fn corpse(s: &mut Server, owner: Option<(u32, &str)>) -> u16 {
        let id = s.entity.get_free_id();
        let mut c = crate::death::Corpse {
            position: [0.0; 4],
            spawn: pod::zeroed(),
            decay: crate::timer::Timer::new(60_000),
            loot: crate::corpse::CorpseLoot::empty(1, 0),
            player: None,
        };
        c.spawn.spawn.spawnId = u32::from(id);
        if let Some((cid, name)) = owner {
            c.player = Some(PlayerCorpseData::for_test(cid, name.as_bytes()));
        }
        s.entity.corpses.insert(id, c);
        id
    }

    fn sent(s: &mut Server, id: u16) -> Vec<(eq_rof2::EmuOp, u32)> {
        s.cl(id)
            .unwrap()
            .outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_DeleteSpawn || *op == OP_NewSpawn)
            .map(|(op, p)| {
                // the spawn id: first in DeleteSpawn_Struct, inside the spawn of NewSpawn_Struct
                let at = if op == OP_NewSpawn {
                    std::mem::offset_of!(crate::structs::emu::NewSpawn_Struct, spawn.spawnId)
                } else {
                    0
                };
                (op, u32::from_le_bytes(p[at..at + 4].try_into().unwrap()))
            })
            .collect()
    }

    fn hide(action: u32) -> Vec<u8> {
        [action.to_le_bytes(), [0; 4]].concat()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn hide_corpse_takes_the_corpses_of_others_away_and_none_brings_them_back() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me", 7);
        let npc = corpse(&mut s, None);
        let mine = corpse(&mut s, Some((7, "Me")));
        let other = corpse(&mut s, Some((8, "Other")));

        // nothing hidden and nothing asked: no packets; neither for the client's own "looted" mode
        s.handle_hide_corpse(me, &hide(0));
        s.handle_hide_corpse(me, &hide(3));
        s.handle_hide_corpse(me, &hide(1)[..7]);
        assert!(sent(&mut s, me).is_empty());
        assert_eq!(s.cl(me).unwrap().hide_corpse_mode, HIDE_CORPSE_NONE);

        // NPC corpses only
        s.handle_hide_corpse(me, &hide(5));
        assert_eq!(sent(&mut s, me), [(OP_DeleteSpawn, u32::from(npc))]);
        assert_eq!(s.cl(me).unwrap().hide_corpse_mode, HIDE_CORPSE_NPC);

        // all: every corpse but the client's own
        s.handle_hide_corpse(me, &hide(1));
        let mut all = sent(&mut s, me);
        all.sort_by_key(|(_, id)| *id);
        let mut want = vec![
            (OP_DeleteSpawn, u32::from(npc)),
            (OP_DeleteSpawn, u32::from(other)),
        ];
        want.sort_by_key(|(_, id)| *id);
        assert_eq!(all, want);

        // none: all three are sent again
        s.handle_hide_corpse(me, &hide(0));
        let back = sent(&mut s, me);
        assert_eq!(back.len(), 3);
        assert!(back.iter().all(|(op, _)| *op == OP_NewSpawn));
        assert!(back.iter().any(|(_, id)| *id == u32::from(mine)));
        assert_eq!(s.cl(me).unwrap().hide_corpse_mode, HIDE_CORPSE_NONE);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn all_but_group_keeps_the_corpses_of_group_members() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me", 7);
        let npc = corpse(&mut s, None);
        let mate = corpse(&mut s, Some((8, "Mate")));
        let stranger = corpse(&mut s, Some((9, "Stranger")));

        // without a group it is "all"
        s.handle_hide_corpse(me, &hide(2));
        assert_eq!(sent(&mut s, me).len(), 3);

        let mut g = crate::groups::Group::new(1, "Me".into());
        g.add_member("Me".into(), 7, false);
        g.add_member("Mate".into(), 8, false);
        s.groups.groups.insert(1, g);
        // coming from "all": the group member's corpse comes back, the others go (again)
        s.cl(me).unwrap().hide_corpse_mode = HIDE_CORPSE_ALL;
        s.handle_hide_corpse(me, &hide(2));
        let mut got = sent(&mut s, me);
        got.sort_by_key(|(_, id)| *id);
        let mut want = vec![
            (OP_DeleteSpawn, u32::from(npc)),
            (OP_NewSpawn, u32::from(mate)),
            (OP_DeleteSpawn, u32::from(stranger)),
        ];
        want.sort_by_key(|(_, id)| *id);
        assert_eq!(got, want);
    }

    #[test]
    fn a_task_timer_is_printed_in_days_hours_and_minutes() {
        assert_eq!(timer_parts(86400 + 2 * 3600 + 3 * 60 + 59), ["1", "2", "3"]);
        assert_eq!(timer_parts(59), ["0", "0", "0"]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_pet_rename_without_the_allowance_is_answered_ineligible() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me", 7);
        let mut p = vec![0u8; 132];
        p[..5].copy_from_slice(b"Fluff");
        s.handle_change_pet_name(me, &p).await;
        let out = &s.cl(me).unwrap().outbox;
        let (_, reply) = out.iter().find(|(op, _)| *op == OP_ChangePetName).unwrap();
        assert_eq!(
            i32::from_le_bytes(reply[128..132].try_into().unwrap()),
            NAME_INELIGIBLE
        );
        // a wrong size is not answered
        s.cl(me).unwrap().outbox.clear();
        s.handle_change_pet_name(me, &p[..100]).await;
        assert!(s.cl(me).unwrap().outbox.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn task_timers_are_listed_once_a_second_at_most() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me", 7);
        s.handle_task_timers(me).await;
        s.cl(me).unwrap().outbox.clear();
        s.handle_task_timers(me).await;
        let out = &s.cl(me).unwrap().outbox;
        assert_eq!(out.len(), 1, "the second ask within the second is refused");
    }
}
