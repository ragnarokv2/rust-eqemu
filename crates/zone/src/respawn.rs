//! The hover window of a dead player (Character:RespawnFromHover): Client::SendRespawnBinds,
//! Handle_OP_RespawnWindow, HandleRespawnFromHover and ClearHover from zone/client.cpp,
//! zone/client_packet.cpp and zone/client_process.cpp. The options are the default two, "Bind
//! Location" and "Resurrect" (AddRespawnOption scripting is not ported).

use eq_rof2::ops::*;

use crate::Server;
use crate::log;
use crate::pod;

/// One line of the respawn window (RespawnOption)
struct RespawnOption {
    name: &'static str,
    zone_id: u32,
    instance_id: u32,
    pos: [f32; 4],
}

impl Server {
    /// The respawn options of client `id`: the bind point, then the resurrection at the corpse
    fn respawn_options(&self, id: u16) -> Vec<RespawnOption> {
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        let b = c.pp.binds[0];
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        vec![
            RespawnOption {
                name: "Bind Location",
                zone_id: b.zone_id,
                instance_id: b.instance_id,
                pos: [b.x, b.y, b.z, b.heading],
            },
            RespawnOption {
                name: "Resurrect",
                zone_id,
                instance_id,
                pos: c.position,
            },
        ]
    }

    /// The hover window of a dead player: its timer and OP_RespawnWindow
    pub(crate) fn start_hover(&mut self, id: u16) {
        let secs = self.rules.i("Character:RespawnFromHoverTimer").max(0) as u32;
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.hover_timer = Some(crate::timer::Timer::new(secs * 1000));
        }
        self.send_respawn_binds(id);
    }

    /// Client::SendRespawnBinds: OP_RespawnWindow fills the Respawn from Death window
    pub(crate) fn send_respawn_binds(&mut self, id: u16) {
        let options = self.respawn_options(id);
        let timer_ms = self.rules.i("Character:RespawnFromHoverTimer").max(0) as u32 * 1000;
        let n = options.len();
        let len = 17 + 26 * n + options.iter().map(|o| o.name.len() + 1).sum::<usize>();
        let mut b = vec![0u8; len];
        let mut at = 0;
        let mut put = |b: &mut Vec<u8>, bytes: &[u8]| {
            b[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(&mut b, &0u32.to_le_bytes()); // initial selection (from 0)
        put(&mut b, &timer_ms.to_le_bytes());
        put(&mut b, &0u32.to_le_bytes());
        put(&mut b, &(n as u32).to_le_bytes());
        for (i, o) in options.iter().enumerate() {
            put(&mut b, &(i as u32).to_le_bytes());
            put(&mut b, &o.zone_id.to_le_bytes());
            for v in o.pos {
                put(&mut b, &v.to_le_bytes());
            }
            put(&mut b, o.name.as_bytes());
            put(&mut b, &[0]);
            put(&mut b, &[u8::from(i + 1 == n)]); // the last one is the resurrection
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_RespawnWindow, b);
        }
    }

    /// Client::Handle_OP_RespawnWindow: the number of the choice
    pub(crate) async fn handle_respawn_window(&mut self, id: u16, d: &[u8]) {
        let Ok(raw) = <[u8; 4]>::try_from(d) else {
            log!(
                Debug,
                "Size mismatch in OP_RespawnWindow expected [4] got [{}]",
                d.len()
            );
            return;
        };
        self.respawn_from_hover(id, u32::from_le_bytes(raw)).await;
    }

    /// Client::HandleRespawnFromHover(option) (the Process timer calls it with 0)
    pub(crate) async fn respawn_from_hover(&mut self, id: u16, option: u32) {
        let Some(c) = self.cl(id) else { return };
        if !c.combat.dead {
            return;
        }
        c.hover_timer = None;
        let options = self.respawn_options(id);
        let last = options.len() - 1;
        // an option they do not have: the bind point
        let valid = option as usize <= last;
        let is_rez = valid && option != 0 && option as usize == last;
        let chosen = &options[if valid { option as usize } else { 0 }];
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        if chosen.zone_id == zone_id && chosen.instance_id == instance_id {
            if is_rez {
                if !self.respawn_resurrect(id).await {
                    // still hovering: the window again, or nothing takes them to the bind point
                    self.start_hover(id);
                    return;
                }
            } else {
                // not a rez: to the bind point in this zone
                let pos = chosen.pos;
                let name = chosen.name;
                if let Some(c) = self.cl(id) {
                    c.pending_rezz_spell_id = 0;
                    let mut p = (zone_id as u16).to_le_bytes().to_vec();
                    p.extend((chosen.instance_id as u16).to_le_bytes());
                    // ZonePlayerToBind_Struct is x, y, z (the encoder keeps that order)
                    for v in pos {
                        p.extend(v.to_le_bytes());
                    }
                    p.extend(name.as_bytes());
                    p.push(0);
                    c.queue(OP_ZonePlayerToBind, p);
                    c.position = pos;
                    // RestoreHealth, RestoreMana, RestoreEndurance
                    c.set_hp(c.max_hp);
                    c.set_mana(c.max_mana);
                    c.set_endurance(c.max_end);
                }
                self.clear_hover(id);
            }
            // EVENT_RESPAWN once they are back in the same zone: the option as asked, 1 for the rez option
            self.quest_event_player_ex(
                crate::quest::Event::Respawn,
                id,
                &option.to_string(),
                u32::from(is_rez),
                None,
                None,
            );
        } else {
            // heading to a different zone
            let (z, i, pos) = (chosen.zone_id, chosen.instance_id, chosen.pos);
            if let Some(c) = self.cl(id) {
                c.pp.zone_id = z as _;
                c.pp.zoneInstance = i as _;
            }
            self.client_save(id, 0).await;
            self.move_pc(id, z, i, pos);
            // MovePC(.., ignorerestrictions 1): the hover timer is off, so a refusal would strand them
            if let Some(c) = self.cl(id) {
                c.zonesummon_ignorerestrictions = 1;
            }
        }
    }

    /// The "Resurrect" option: the hover rez at the pending corpse
    /// False: the corpse could not be marked, so nothing happened and they still hover.
    async fn respawn_resurrect(&mut self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return true;
        };
        if c.pending_rezz_exp < 0 || c.pending_rezz_spell_id == 0 {
            log!(Debug, "Unexpected Rezz from hover request");
            return true;
        }
        let (spell, name) = (c.pending_rezz_spell_id, c.pending_rezz_corpse_name.clone());
        if !self.mark_rezzed(id).await {
            return false;
        }
        let corpse = self.corpse_by_name(name.as_bytes());
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let Some(c) = self.cl(id) else { return true };
        c.set_hp(c.max_hp / 5);
        let mut pos = c.position;
        if let Some(cp) = corpse.and_then(|cid| self.entity.corpses.get(&cid)) {
            pos[..3].copy_from_slice(&cp.position[..3]);
        }
        let Some(c) = self.cl(id) else { return true };
        c.position = pos;
        let mut p = (zone_id as u16).to_le_bytes().to_vec();
        p.extend((instance_id as u16).to_le_bytes());
        // ZonePlayerToBind_Struct is x, y, z (the encoder keeps that order)
        for v in pos {
            p.extend(v.to_le_bytes());
        }
        p.extend(b"Resurrect\0");
        c.queue(OP_ZonePlayerToBind, p);
        self.clear_hover(id);
        // OPRezzAnswer(1, ...) without the move: the client is already there
        let pos = [pos[0], pos[1], pos[2]];
        self.rezz_answer(id, 1, spell, zone_id, instance_id, pos)
            .await;
        if let Some(p) = corpse.and_then(|cid| {
            self.entity
                .corpses
                .get_mut(&cid)
                .and_then(|c| c.player.as_mut())
        }) {
            // IsRezzed(true) then CompleteResurrection()
            p.rezzed = true;
            p.complete_resurrection(false);
        }
        if let Some(c) = corpse {
            self.save_player_corpse(c).await;
        }
        true
    }

    /// Client::ClearHover: the player is back among the living
    fn clear_hover(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // the OP_ZoneEntry of ClearHover: our spawn, NPC 0, z lifted by 6, to everyone (`QueueClients(this, outapp, false)`
        // does not skip the sender: the client gets its own spawn again too), then, for UF and later, its buffs
        let mut ns = c.fill_spawn_struct(false);
        ns.spawn.NPC = 0;
        let z = ns.spawn.z();
        ns.spawn.set_z(z + 6);
        c.combat.dead = false;
        c.current_hp = i64::from(c.pp.cur_hp);
        self.entity
            .queue_clients(Some(id), false, OP_ZoneEntry, pod::bytes(&ns));
        self.send_buffs_packet(id);
    }
}
