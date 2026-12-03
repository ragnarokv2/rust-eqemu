//! Client opcodes of upstream client_packet.cpp that were still missing after the earlier audits (1d9cb5c):
//! `OP_Animation`, `OP_Damage` (falling damage relay), `OP_Death`, `OP_HideCorpse`, `OP_RemoveTrap`,
//! `OP_TaskHistoryRequest`, `OP_TradeSkillRecipeInspect` and `OP_VoiceMacroIn`.
use eq_rof2::EmuOp;
use eq_rof2::ops::*;

use crate::{Server, log, pod};

const HIDE_CORPSE_NONE: u32 = 0;
const HIDE_CORPSE_ALL: u32 = 1;
const HIDE_CORPSE_ALL_BUT_GROUP: u32 = 2;
const HIDE_CORPSE_LOOTED: u32 = 3;
const HIDE_CORPSE_NPC: u32 = 5;
const DAMAGE_TYPE_FALLING: u8 = 0xFC;
/// `HIGHEST_SKILL` (Skill2HPiercing)
const HIGHEST_SKILL: u32 = 77;
/// string_ids.h NOT_YOUR_TRAP
const SPELL_FAILURE: u32 = 289;
const NOT_YOUR_TRAP: u32 = 3671;
const VOICE_MACRO_GROUP: u32 = 2;
const VOICE_MACRO_RAID: u32 = 3;

/// `GetPlayerRaceValue` * 2 + gender (`WorldServer::SendVoiceMacro`); a race that is not a player race
/// (Race::Doug, 0) speaks with its base race.
pub(crate) fn voice_value(race: u16, base_race: u16, gender: u8) -> u32 {
    let player_race = |r: u16| -> u32 {
        match r {
            1..=12 => u32::from(r),
            128 => 13,
            130 => 14,
            330 => 15,
            522 => 16,
            _ => 0,
        }
    };
    let mut v = player_race(race);
    if v == 0 {
        // kept from the C++: the base race goes in as it is, not as a race index
        v = u32::from(base_race);
    }
    v * 2 + u32::from(gender)
}

impl Server {
    /// False = no handler here.
    pub(crate) async fn handle_ops_w3(&mut self, id: u16, op: EmuOp, d: &[u8]) -> bool {
        match op {
            OP_Animation => {
                if d.len() != 4 {
                    log!(
                        Error,
                        "Received invalid sized OP_Animation: got [{}], expected [4]",
                        d.len()
                    );
                } else {
                    // Animation_Struct { spawnid u16, speed u8, action u8 }: the spawn id is not checked
                    self.do_anim_speed(id, d[3], d[2]);
                }
            }
            OP_Damage => {
                if d.len() != 30 {
                    log!(
                        Error,
                        "Received invalid sized OP_Damage: got [{}], expected [30]",
                        d.len()
                    );
                } else {
                    // the sender of falling damage does not get its own packet back
                    self.entity
                        .queue_clients(Some(id), d[4] == DAMAGE_TYPE_FALLING, OP_Damage, d);
                }
            }
            OP_Death => self.handle_death_op(id, d),
            OP_AggroMeterLockTarget => self.handle_aggro_meter_lock_target(id, d),
            OP_HideCorpse => self.handle_hide_corpse(id, d),
            OP_RemoveTrap => {
                if d.len() != 4 {
                    log!(
                        Debug,
                        "Size mismatch in OP_RemoveTrap expected 4 got [{}]",
                        d.len()
                    );
                } else if let Some(c) = self.cl(id) {
                    // no auras (and so no traps of the player's) are ported: no id is "a trap of yours"
                    c.message_string(SPELL_FAILURE, NOT_YOUR_TRAP);
                }
            }
            OP_TaskHistoryRequest => self.handle_task_history_request(id, d),
            OP_TaskTimers => self.handle_task_timers(id).await,
            OP_TradeSkillRecipeInspect => self.handle_recipe_inspect(id, d).await,
            OP_VoiceMacroIn => self.handle_voice_macro_in(id, d),
            _ => return false,
        }
        true
    }

    /// Handle_OP_Death: a client that is alive in the zone has hit points left (a death is processed
    /// at once here, so a client at 0 is already dead): nothing is left for the packet to do.
    fn handle_death_op(&mut self, id: u16, d: &[u8]) {
        // Death_Struct, 32 bytes; attack_skill above HIGHEST_SKILL is dropped before the HP check
        if d.len() != 32 || u32::from_le_bytes([d[20], d[21], d[22], d[23]]) > HIGHEST_SKILL {
            return;
        }
        log!(
            Debug,
            "OP_Death from client [{id}] ignored: deaths are decided by the zone"
        );
    }

    /// Handle_OP_HideCorpse + EntityList::HideCorpses / SendZoneCorpses.
    fn handle_hide_corpse(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            log!(
                Debug,
                "Size mismatch in OP_HideCorpse expected [8] got [{}]",
                d.len()
            );
            return;
        }
        let action = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let Some((mode, my_char)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (u32::from(c.hide_corpse_mode), c.character_id))
        else {
            return;
        };
        if action == HIDE_CORPSE_LOOTED || (mode == HIDE_CORPSE_NONE && action == HIDE_CORPSE_NONE)
        {
            return;
        }
        let mut new_mode = action;
        let group: Option<Vec<Vec<u8>>> = if new_mode == HIDE_CORPSE_ALL_BUT_GROUP {
            let g = self
                .group_id_of_client(id)
                .and_then(|g| self.groups.get_group(g));
            if g.is_none() {
                new_mode = HIDE_CORPSE_ALL;
            }
            g.map(|g| {
                g.members
                    .iter()
                    .map(|m| m.name.as_bytes().to_vec())
                    .collect()
            })
        } else {
            None
        };
        let mut out: Vec<OpData> = vec![];
        for (cid, c) in &self.entity.corpses {
            let spawn = pod::to_vec(&c.spawn);
            if new_mode == HIDE_CORPSE_NONE {
                // SendZoneCorpses: every corpse again, the client's own included
                out.push(OpData::Spawn(spawn));
                continue;
            }
            let owner = c.player.as_ref();
            if owner.is_some_and(|p| p.character_id == my_char) {
                continue;
            }
            let despawn = pod::to_vec(&crate::structs::emu::DeleteSpawn_Struct {
                spawn_id: u32::from(*cid),
                Decay: 0,
            });
            if new_mode == HIDE_CORPSE_ALL || (new_mode == HIDE_CORPSE_NPC && owner.is_none()) {
                out.push(OpData::Despawn(despawn));
            } else if new_mode == HIDE_CORPSE_ALL_BUT_GROUP {
                let in_group = owner.is_some_and(|p| {
                    group
                        .as_ref()
                        .is_some_and(|g| g.iter().any(|m| m.eq_ignore_ascii_case(&p.owner)))
                });
                if !in_group {
                    out.push(OpData::Despawn(despawn));
                } else if mode == HIDE_CORPSE_ALL {
                    out.push(OpData::Spawn(spawn));
                }
            }
        }
        if let Some(c) = self.cl(id) {
            for data in out {
                match data {
                    OpData::Spawn(b) => c.queue_connected(OP_NewSpawn, b),
                    OpData::Despawn(b) => c.queue_connected(OP_DeleteSpawn, b),
                }
            }
            c.hide_corpse_mode = action as u8;
        }
    }

    /// Handle_OP_TaskHistoryRequest -> ClientTaskState::SendTaskHistory
    fn handle_task_history_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            log!(
                Debug,
                "Size mismatch in OP_TaskHistoryRequest expected [4] got [{}]",
                d.len()
            );
            return;
        }
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        let index = i32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        // only the 50 most recent completed tasks were sent: the client's index counts from there
        let done = &c.tasks.completed_tasks;
        let adjusted = if done.len() > 50 {
            index.wrapping_add((done.len() - 50) as i32)
        } else {
            index
        };
        if adjusted < 0 || adjusted as usize >= done.len() {
            return;
        }
        let comp = &done[adjusted as usize];
        let Some(task) = self.tasks.get_task(comp.task_id) else {
            return;
        };
        let acts: Vec<_> = task
            .activities
            .iter()
            .enumerate()
            .filter(|(i, _)| comp.activity_done.get(*i).copied().unwrap_or(false))
            .map(|(_, a)| a)
            .collect();
        let mut b = Vec::new();
        b.extend_from_slice(&(index as u32).to_le_bytes());
        b.extend_from_slice(&(acts.len() as u32).to_le_bytes());
        for a in acts {
            b.extend_from_slice(&(a.activity_type as u32).to_le_bytes());
            b.extend_from_slice(a.target_name.as_bytes());
            b.push(0);
            b.extend_from_slice(a.item_list.as_bytes());
            b.push(0);
            b.extend_from_slice(&(a.goal_count as u32).to_le_bytes());
            b.extend_from_slice(&u32::MAX.to_le_bytes());
            b.extend_from_slice(&u32::MAX.to_le_bytes());
            b.extend_from_slice(&(a.zone_ids.first().copied().unwrap_or(0) as u32).to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(a.description_override.as_bytes());
            b.push(0);
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_TaskHistoryReply, b);
        }
    }

    /// Handle_OP_TradeSkillRecipeInspect: the item a recipe makes (the first success entry), as an item link.
    async fn handle_recipe_inspect(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            log!(
                Error,
                "Invalid size for TradeSkillRecipeInspect_Struct: Expected: [8] Got: [{}]",
                d.len()
            );
            return;
        }
        // TradeSkillRecipeInspect_Struct { u32 recipe_id; u32 unknown }
        let recipe_id = i32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let t = self.db.t("tradeskill_recipe_entries");
        let q = format!(
            "SELECT item_id FROM {t} WHERE `recipe_id` = {recipe_id} AND `componentcount` = 0 \
             AND `successcount` > 0 ORDER BY `id` ASC LIMIT 1"
        );
        let Some(rows) = self.content_raw_ok(&q).await else {
            return;
        };
        let Some(item_id) = rows
            .first()
            .and_then(|r| crate::db::cell(r, 0))
            .and_then(|s| s.parse::<u32>().ok())
        else {
            return;
        };
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        let inst =
            crate::item_instance::ItemInstance::create_base(item, 0, &mut self.items.serials);
        self.send_item_packet(id, 0, &inst, crate::inventory::packet_type::VIEW_LINK);
    }

    /// Handle_OP_VoiceMacroIn -> Client::VoiceMacroReceived -> WorldServer::SendVoiceMacro.
    fn handle_voice_macro_in(&mut self, id: u16, d: &[u8]) {
        // VoiceMacroIn_Struct { Unknown000[64]; u32 Type; char Target[64]; u32 Unknown132; u32 MacroNumber }
        if d.len() != 140 {
            log!(
                Debug,
                "Size mismatch in OP_VoiceMacroIn expected [140] got [{}]",
                d.len()
            );
            return;
        }
        if !self.rules.b("Chat:EnableVoiceMacros") {
            return;
        }
        let typ = u32::from_le_bytes([d[64], d[65], d[66], d[67]]);
        let number = u32::from_le_bytes([d[136], d[137], d[138], d[139]]);
        let group_or_raid = match typ {
            VOICE_MACRO_GROUP => match self.group_id_of_client(id) {
                Some(g) => g,
                None => return,
            },
            VOICE_MACRO_RAID => {
                let name = self
                    .entity
                    .clients
                    .get(&id)
                    .map(|c| String::from_utf8_lossy(&c.name).to_string());
                match name.and_then(|n| self.raid_id_of(&n)) {
                    Some(r) => r,
                    None => return,
                }
            }
            _ => 0,
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut p = vec![0u8; 140];
        let n = c.name.len().min(63);
        p[..n].copy_from_slice(&c.name[..n]);
        if typ == 1 {
            // VoiceMacroTell: the target name (strcpy: up to its terminator)
            let t = &d[68..132];
            let end = t.iter().position(|&b| b == 0).unwrap_or(63).min(63);
            p[64..64 + end].copy_from_slice(&t[..end]);
        } else {
            p[64..68].copy_from_slice(&group_or_raid.to_le_bytes());
        }
        p[128..132].copy_from_slice(&typ.to_le_bytes());
        let voice = voice_value(c.race, c.pp.race as u16, c.gender);
        p[132..136].copy_from_slice(&voice.to_le_bytes());
        p[136..140].copy_from_slice(&number.to_le_bytes());
        self.world.send(crate::worldops::OP_VOICE_MACRO, &p);
    }
}

enum OpData {
    Spawn(Vec<u8>),
    Despawn(Vec<u8>),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut ids = vec![];
        for _ in 0..2 {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            ids.push(s.entity.add_client(c));
        }
        s.entity.corpses.insert(
            700,
            crate::death::Corpse {
                position: [1.0, 2.0, 3.0, 0.0],
                spawn: crate::pod::zeroed(),
                decay: crate::timer::Timer::new(600_000),
                loot: crate::corpse::CorpseLoot::empty(10, 0),
                player: None,
            },
        );
        (s, ids[0], ids[1])
    }

    fn ops(s: &Server, id: u16) -> Vec<EmuOp> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .map(|(o, _)| *o)
            .collect()
    }

    fn hide(action: u32) -> Vec<u8> {
        let mut d = action.to_le_bytes().to_vec();
        d.extend([0; 4]);
        d
    }

    #[tokio::test]
    async fn hide_corpse_despawns_and_restores() {
        let (mut s, a, _) = fixture();
        // none -> none, looted and wrong sizes do nothing
        for d in [hide(0), hide(3), vec![1, 0, 0]] {
            assert!(s.handle_ops_w3(a, OP_HideCorpse, &d).await);
        }
        assert!(ops(&s, a).is_empty());
        assert_eq!(s.entity.clients[&a].hide_corpse_mode, 0);
        // all: the NPC corpse goes (without decay); only this client is told
        s.handle_ops_w3(a, OP_HideCorpse, &hide(1)).await;
        assert_eq!(ops(&s, a), vec![OP_DeleteSpawn]);
        assert_eq!(s.entity.clients[&a].hide_corpse_mode, 1);
        let (_, b) = &s.entity.clients[&a].outbox[0];
        assert_eq!(u32::from_le_bytes([b[0], b[1], b[2], b[3]]), 700);
        assert_eq!(b[4], 0);
        // none again: every corpse is spawned again
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        s.handle_ops_w3(a, OP_HideCorpse, &hide(0)).await;
        assert_eq!(ops(&s, a), vec![OP_NewSpawn]);
        // all-but-group without a group hides everything, like all
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        s.handle_ops_w3(a, OP_HideCorpse, &hide(2)).await;
        assert_eq!(ops(&s, a), vec![OP_DeleteSpawn]);
        // NPC only
        s.handle_ops_w3(a, OP_HideCorpse, &hide(5)).await;
        assert_eq!(ops(&s, a), vec![OP_DeleteSpawn, OP_DeleteSpawn]);
    }

    #[tokio::test]
    async fn falling_damage_is_not_echoed_but_other_damage_is() {
        let (mut s, a, b) = fixture();
        let mut d = vec![0u8; 30];
        d[4] = 0xFC;
        s.handle_ops_w3(a, OP_Damage, &d).await;
        assert!(ops(&s, a).is_empty());
        assert_eq!(ops(&s, b), vec![OP_Damage]);
        d[4] = 1;
        s.handle_ops_w3(a, OP_Damage, &d).await;
        assert_eq!(ops(&s, a), vec![OP_Damage]);
        // wrong size
        s.handle_ops_w3(a, OP_Damage, &d[..29]).await;
        assert_eq!(ops(&s, b).len(), 2);
    }

    #[tokio::test]
    async fn remove_trap_says_it_is_not_yours_and_death_is_quiet() {
        let (mut s, a, _) = fixture();
        s.handle_ops_w3(a, OP_RemoveTrap, &[1, 0, 0]).await;
        assert!(ops(&s, a).is_empty());
        s.handle_ops_w3(a, OP_RemoveTrap, &[1, 0, 0, 0]).await;
        assert_eq!(ops(&s, a), vec![OP_SimpleMessage]);
        s.handle_ops_w3(a, OP_Death, &[0; 32]).await;
        s.handle_ops_w3(a, OP_Death, &[0; 3]).await;
        assert_eq!(ops(&s, a).len(), 1);
        assert!(!s.handle_ops_w3(a, OP_Jump, &[]).await);
    }

    #[tokio::test]
    async fn voice_macro_and_task_history_need_their_state() {
        let (mut s, a, _) = fixture();
        // no group: a group macro goes nowhere; a wrong size is dropped
        let mut d = vec![0u8; 140];
        d[64] = 2;
        s.handle_ops_w3(a, OP_VoiceMacroIn, &d).await;
        s.handle_ops_w3(a, OP_VoiceMacroIn, &d[..10]).await;
        // task history: no completed tasks, a bad index or size is silent
        s.handle_ops_w3(a, OP_TaskHistoryRequest, &[0, 0, 0, 0])
            .await;
        s.handle_ops_w3(a, OP_TaskHistoryRequest, &[255, 255, 255, 255])
            .await;
        s.handle_ops_w3(a, OP_TaskHistoryRequest, &[0]).await;
        assert!(ops(&s, a).is_empty());
    }

    #[test]
    fn voice_follows_the_player_race_and_gender() {
        assert_eq!(voice_value(1, 1, 0), 2);
        assert_eq!(voice_value(12, 12, 1), 25);
        assert_eq!(voice_value(128, 128, 1), 27);
        assert_eq!(voice_value(522, 522, 0), 32);
        // an illusion uses the base race value as it is (a C++ quirk: no race index)
        assert_eq!(voice_value(49, 330, 1), 661);
    }
}
