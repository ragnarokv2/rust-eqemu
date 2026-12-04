//! The small WorldServer::HandleMessage cases that act on one client or one spawn point:
//! ServerOP_ZonePlayer, GMGoto, KillPlayer, Revoke, FlagUpdate, CameraShake, VoiceMacro,
//! SpawnStatusChange, UpdateSpawn, SpawnPlayerCorpse.
//!
//! SpawnPlayerCorpse loads the corpse row and puts the corpse in the zone; RefreshCensorship
//! reloads the profanity list (profanity.rs).
//! Not acted on, by design: QGlobalUpdate/Delete (the upstream cache of quest globals is told of a
//! change another zone made; quest globals are read from the table on every call here, so there is
//! no cache to update). ServerOP_RaidNote is handled in raids.rs.

use eq_rof2::ops::{OP_CameraEffect, OP_GMKill, OP_VoiceMacroOut};

use crate::Server;
use crate::worldserver::chat;

pub const OP_ZONE_SHUTDOWN: u16 = 0x0005;
pub const OP_ZONE_BOOTUP: u16 = 0x0006;
pub const OP_KICK_PLAYER: u16 = 0x000D;
pub const OP_UPTIME: u16 = 0x001D;
pub const OP_OOC_MUTE: u16 = 0x002D;
pub const OP_VOICE_MACRO: u16 = 0x000F;
pub const OP_FLAG_UPDATE: u16 = 0x0018;
pub const OP_GM_GOTO: u16 = 0x0019;
pub const OP_KILL_PLAYER: u16 = 0x001F;
pub const OP_REVOKE: u16 = 0x002E;
pub const OP_SPAWN_STATUS_CHANGE: u16 = 0x0040;
pub const OP_UPDATE_SPAWN: u16 = 0x003F;
pub const OP_CAMERA_SHAKE: u16 = 0x4000;
pub const OP_SPAWN_PLAYER_CORPSE: u16 = 0x0038;

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

fn name_at(d: &[u8], o: usize, len: usize) -> Option<String> {
    let f = d.get(o..o + len)?;
    let end = f.iter().position(|&b| b == 0).unwrap_or(len);
    Some(eq_db_repos::latin1_decode(&f[..end]))
}

impl Server {
    /// ServerOP_ZonePlayer: ServerZonePlayer_Struct { adminname[64], adminrank i16,
    /// ignorerestrictions u8, name[64], zone[25], instance_id u32 (at 156), x y z f32 }
    pub(crate) async fn world_zone_player(&mut self, d: &[u8]) {
        if d.len() < 172 {
            return;
        }
        let (Some(admin), Some(name), Some(zone)) =
            (name_at(d, 0, 64), name_at(d, 67, 64), name_at(d, 131, 25))
        else {
            return;
        };
        let rank = i16::from_le_bytes([d[64], d[65]]);
        let ignore = d[66];
        let instance = u32_at(d, 156).unwrap_or(0);
        let pos = [
            f32::from_bits(u32_at(d, 160).unwrap_or(0)),
            f32::from_bits(u32_at(d, 164).unwrap_or(0)),
            f32::from_bits(u32_at(d, 168).unwrap_or(0)),
        ];
        let Some(id) = self.entity.by_name(name.as_bytes()) else {
            return;
        };
        let zone_id = self.store.zone_id(&zone);
        let long = self
            .store
            .zone_long_name(zone_id)
            .unwrap_or_default()
            .to_string();
        let (anon, status, heading, cid) = match self.cl(id) {
            Some(c) => (c.pp.anon, c.admin, c.position[3], c.character_id),
            None => return,
        };
        if admin.eq_ignore_ascii_case(&name) {
            if let Some(c) = self.cl(id) {
                c.message(chat::WHITE, &format!("Zoning to {long} ({zone_id})."));
            }
        } else if anon == 1 && status > rank {
            return;
        } else {
            let mut shown = name.to_lowercase();
            if let Some(f) = shown.get_mut(..1) {
                f.make_ascii_uppercase();
            }
            self.send_emote_message(
                Some(admin.as_bytes()),
                0,
                chat::WHITE,
                &format!(
                    "Summoning {shown} to {:.2}, {:.2}, {:.2} in {long} ({zone_id}).",
                    pos[0], pos[1], pos[2]
                ),
            );
        }
        if instance != 0 {
            let db = self.db.clone();
            if let Some(old) = db.get_instance_ids(zone_id, cid).await.first().copied() {
                db.remove_client_from_instance(old, cid).await;
            }
            db.add_client_to_instance(instance as u16, cid).await;
        }
        // MovePC(.., GMSummon)
        self.move_pc_mode(
            id,
            zone_id,
            instance,
            [pos[0], pos[1], pos[2], heading],
            crate::client::ZoneMode::GMSummon,
        );
        let _ = ignore;
    }

    /// ServerOP_GMGoto: ServerGMGoto_Struct { myname[64], gotoname[64], admin i16 }: the target
    /// is here, so the GM is sent to its place by a ServerOP_ZonePlayer.
    pub(crate) fn world_gm_goto(&mut self, d: &[u8]) {
        // sizeof(ServerGMGoto_Struct): 64 + 64 + an int16, no padding (2 byte alignment)
        if d.len() != 130 || self.zone.is_none() {
            return;
        }
        let (Some(me), Some(target)) = (name_at(d, 0, 64), name_at(d, 64, 64)) else {
            return;
        };
        let Some(id) = self.entity.by_name(target.as_bytes()) else {
            self.send_emote_message(
                Some(me.as_bytes()),
                0,
                chat::RED,
                &format!("Error: {target} not found"),
            );
            return;
        };
        let Some((pos, clean)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.position, String::from_utf8_lossy(&c.name).to_string()))
        else {
            return;
        };
        let Some((desc, short, inst)) = self
            .zone
            .as_ref()
            .map(|z| (z.description(), z.short_name.clone(), z.instance_id))
        else {
            return;
        };
        self.send_emote_message(
            Some(me.as_bytes()),
            0,
            chat::RED,
            &format!(
                "Summoning you to {clean} in {desc} at {:.2}, {:.2}, {:.2}",
                pos[0], pos[1], pos[2]
            ),
        );
        let mut p = vec![0u8; 172];
        let put = |p: &mut [u8], o: usize, s: &str, max: usize| {
            let b = eq_db_repos::latin1_encode(s);
            let n = b.len().min(max - 1);
            p[o..o + n].copy_from_slice(&b[..n]);
        };
        put(&mut p, 0, &me, 64);
        put(&mut p, 67, &me, 64);
        put(&mut p, 131, &short, 25);
        p[156..160].copy_from_slice(&inst.to_le_bytes());
        for (i, v) in pos[..3].iter().enumerate() {
            p[160 + i * 4..164 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        self.world.send(crate::servertalk::OP_ZONE_PLAYER, &p);
    }

    /// ServerOP_KillPlayer: ServerKillPlayer_Struct { gmname[64], target[64], admin i16 }
    pub(crate) fn world_kill_player(&mut self, d: &[u8]) {
        if d.len() < 130 {
            return;
        }
        let (Some(gm), Some(target)) = (name_at(d, 0, 64), name_at(d, 64, 64)) else {
            return;
        };
        let admin = i16::from_le_bytes([d[128], d[129]]);
        let Some(id) = self.entity.by_name(target.as_bytes()) else {
            return;
        };
        let (status, anon) = match self.cl(id) {
            Some(c) => (c.admin, c.pp.anon),
            None => return,
        };
        if admin >= status {
            // Client::GMKill: OP_GMKill to the client, which then kills itself
            let mut p = vec![0u8; 129];
            // the bytes of the name, not the length of its text (a byte above 0x7F is two there)
            let name = eq_db_repos::latin1_encode(&target);
            let n = name.len().min(63);
            p[..n].copy_from_slice(&name[..n]);
            if let Some(c) = self.cl(id) {
                c.queue(OP_GMKill, p);
            }
            let place = self
                .zone
                .as_ref()
                .map(|z| format!("in {}", z.description()))
                .unwrap_or_default();
            self.send_emote_message(
                Some(gm.as_bytes()),
                0,
                chat::WHITE,
                &format!("Remote Kill | {target} killed{place}"),
            );
        } else if anon != 1 {
            self.send_emote_message(
                Some(gm.as_bytes()),
                0,
                chat::WHITE,
                &format!("Remote Kill | Your Status Level is not high enough to kill {target}"),
            );
        }
    }

    /// ServerOP_Revoke: RevokeStruct { adminname[64], name[64], toggle u8 }
    pub(crate) fn world_revoke(&mut self, d: &[u8]) {
        if d.len() < 129 {
            return;
        }
        let (Some(admin), Some(name)) = (name_at(d, 0, 64), name_at(d, 64, 64)) else {
            return;
        };
        let toggle = d[128] != 0;
        let Some(id) = self.entity.by_name(name.as_bytes()) else {
            return;
        };
        let desc = self
            .zone
            .as_ref()
            .map(|z| z.description())
            .unwrap_or_default();
        self.send_emote_message(
            Some(admin.as_bytes()),
            0,
            chat::WHITE,
            &format!(
                "Zone {desc} | {} {name}.",
                if toggle { "Revoking" } else { "Unrevoking" }
            ),
        );
        if let Some(c) = self.cl(id) {
            c.revoked = toggle;
        }
    }

    /// ServerOP_FlagUpdate: the account id; Client::UpdateAdmin(from_database) reloads the status.
    pub(crate) async fn world_flag_update(&mut self, d: &[u8]) {
        let Some(acc) = u32_at(d, 0) else { return };
        let Some(id) = self.entity.by_account_id(acc) else {
            return;
        };
        let a = self.db.load_account(acc).await;
        if !a.found {
            return;
        }
        {
            let Some(c) = self.cl(id) else { return };
            if c.admin == a.status {
                return;
            }
            apply_status(c, a.status);
        }
        self.client_update_who(id, 0);
    }

    /// ServerOP_CameraShake: ServerCameraShake_Struct { duration u32, intensity f32 } to everyone
    pub(crate) fn world_camera_shake(&mut self, d: &[u8]) {
        if d.len() < 8 || self.zone.is_none() {
            return;
        }
        self.entity
            .queue_clients(None, true, OP_CameraEffect, &d[..8]);
    }

    /// ServerOP_VoiceMacro: ServerVoiceMacro_Struct { From[64], To[64]/GroupID/RaidID, Type u32 (128),
    /// Voice u32, MacroNumber u32 }; sent on as OP_VoiceMacroOut { From[64], Type, Voice, MacroNumber }
    pub(crate) fn world_voice_macro(&mut self, d: &[u8]) {
        if d.len() < 140 || self.zone.is_none() {
            return;
        }
        let (Some(from), Some(typ), Some(voice), Some(num)) = (
            name_at(d, 0, 64),
            u32_at(d, 128),
            u32_at(d, 132),
            u32_at(d, 136),
        ) else {
            return;
        };
        // VoiceMacroOut_Struct: From[64], Type, 4 unknown bytes, Voice (72), MacroNumber (76), 60
        // unknown bytes
        let mut out = vec![0u8; 140];
        let name = eq_db_repos::latin1_encode(&from);
        let n = name.len().min(63);
        out[..n].copy_from_slice(&name[..n]);
        out[64..68].copy_from_slice(&typ.to_le_bytes());
        out[72..76].copy_from_slice(&voice.to_le_bytes());
        out[76..80].copy_from_slice(&num.to_le_bytes());
        let to: Vec<u16> = match typ {
            // VoiceMacroTell
            1 => name_at(d, 64, 64)
                .and_then(|n| self.entity.by_name(n.as_bytes()))
                .into_iter()
                .collect(),
            // VoiceMacroGroup
            2 => self.cz_clients(&crate::czww::Who::Group(u32_at(d, 64).unwrap_or(0))),
            // VoiceMacroRaid
            3 => self.cz_clients(&crate::czww::Who::Raid(u32_at(d, 64).unwrap_or(0))),
            _ => vec![],
        };
        for id in to {
            if let Some(c) = self.cl(id) {
                c.queue(OP_VoiceMacroOut, out.clone());
            }
        }
    }

    /// ServerOP_SpawnStatusChange: ServerSpawnStatusChange_Struct { id u32, new_status u8,
    /// instance_id u32 }
    pub(crate) async fn world_spawn_status_change(&mut self, d: &[u8]) {
        let (Some(id), Some(&status), Some(inst)) = (u32_at(d, 0), d.get(4), u32_at(d, 8)) else {
            return;
        };
        let Some(z) = self.zone.as_mut() else { return };
        if inst != z.instance_id {
            return;
        }
        let Some(i) = z.spawns.spawn2_list.iter().position(|s| s.spawn2_id == id) else {
            return;
        };
        if status == 0 {
            // Spawn2::Disable: the NPC goes, the point stops spawning
            let npc = z.spawns.spawn2_list[i].npc;
            z.spawns.spawn2_list[i].enabled = false;
            if let Some(n) = npc {
                self.npc_depop(n, false).await;
            }
        } else {
            z.spawns.spawn2_list[i].enabled = true;
        }
    }

    /// ServerOP_UpdateSpawn: UpdateSpawnTimer_Struct { id u32, duration u32 }: a point with no
    /// NPC gets a new respawn timer
    pub(crate) fn world_update_spawn(&mut self, d: &[u8]) {
        let (Some(id), Some(duration)) = (u32_at(d, 0), u32_at(d, 4)) else {
            return;
        };
        let Some(z) = self.zone.as_mut() else { return };
        if let Some(s) = z.spawns.spawn2_list.iter_mut().find(|s| s.spawn2_id == id)
            && s.npc.is_none()
        {
            s.timer.start(duration);
        }
    }
}

impl Server {
    pub(crate) async fn world_op_deferred(&mut self, op: u16, d: &[u8]) {
        match op {
            OP_FLAG_UPDATE => self.world_flag_update(d).await,
            OP_SPAWN_STATUS_CHANGE => self.world_spawn_status_change(d).await,
            OP_UPDATE_SPAWN => self.world_update_spawn(d),
            crate::servertalk::OP_ZONE_PLAYER => self.world_zone_player(d).await,
            _ => {}
        }
    }
}

/// A new account status for a client in the zone. Deviation: the character's GM flag counts only with GM
/// status (80), so a demotion clears it (upstream keeps the flag).
fn apply_status(c: &mut crate::client::Client, status: i16) {
    c.admin = status;
    if status < crate::chat::STATUS_QUEST_TROUPE {
        c.pp.gm = 0;
    }
}

impl Server {
    /// ServerOP_SpawnPlayerCorpse (SpawnPlayerCorpse_Struct { player_corpse_id u32, zone_id u32 }):
    /// `LoadCharacterCorpse(id)` then `Corpse::Spawn`, the corpse in the zone and its spawn packet
    /// to the clients.
    pub async fn world_spawn_player_corpse(&mut self, d: &[u8]) {
        use eq_db_repos::tables::character_corpses::CharacterCorpses;
        let Some(corpse_id) = u32_at(d, 0) else {
            return;
        };
        let short = self.zone.as_ref().map(|z| z.short_name.clone());
        let db = self.db.clone();
        let row = match db.conn().await {
            Ok(mut c) => db
                .repo::<CharacterCorpses>()
                .get_where(&mut c, &format!("`id` = {corpse_id} LIMIT 1"))
                .await
                .ok()
                .and_then(|v| v.into_iter().next()),
            Err(_) => None,
        };
        let corpse = match row {
            Some(r) => self.corpse_from_row(&r).await,
            None => None,
        };
        let Some(corpse) = corpse else {
            crate::log!(
                Error,
                "Unable to load player corpse id [{corpse_id}] for zone [{}]",
                short.unwrap_or_default()
            );
            return;
        };
        let id = self.add_player_corpse(corpse, None);
        if let Some(c) = self.entity.corpses.get(&id) {
            let spawn = c.spawn;
            self.entity.queue_clients(
                None,
                false,
                eq_rof2::ops::OP_NewSpawn,
                crate::pod::bytes(&spawn),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

    #[tokio::test(flavor = "current_thread")]
    async fn gm_goto_takes_the_130_byte_struct_and_nothing_else() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
        ));
        client(&mut s, "Target", 0);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let mut b = vec![0u8; 130];
        put(&mut b, 0, "Gm");
        put(&mut b, 64, "Target");
        // the old 132 byte size is refused, a short one too
        let mut long = b.clone();
        long.extend([0, 0]);
        s.world_gm_goto(&long);
        s.world_gm_goto(&b[..129]);
        assert!(rx.try_recv().is_err(), "a wrong size sends nothing");
        s.world_gm_goto(&b);
        let ops: Vec<u16> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| u16::from_le_bytes([f[9], f[10]]))
            .collect();
        assert!(
            ops.contains(&crate::servertalk::OP_ZONE_PLAYER),
            "the GM is sent after the target: {ops:?}"
        );
    }

    /// A name with bytes above 0x7F is longer as text than as bytes (found by the world link fuzz at
    /// 600 seeds): the voice macro and the kill go out with the name's bytes.
    #[test]
    fn a_name_with_high_bytes_is_copied_by_its_bytes() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
        ));
        let id = client(&mut s, "Target", 0);
        let high = [0xE9u8; 63];
        // ServerVoiceMacro_Struct: From[64], To[64], Type 1 (a tell), Voice, MacroNumber
        let mut voice = vec![0u8; 140];
        voice[..63].copy_from_slice(&high);
        put(&mut voice, 64, "Target");
        voice[128] = 1;
        s.world_voice_macro(&voice);
        let sent: Vec<Vec<u8>> = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_VoiceMacroOut)
            .map(|(_, d)| d.clone())
            .collect();
        assert_eq!(sent.len(), 1, "the tell reaches its target");
        assert_eq!((&sent[0][..63], sent[0][63]), (&high[..], 0));
        // ServerKillPlayer_Struct: gmname[64], target[64], admin: no client of that name, nothing breaks
        let mut kill = vec![0u8; 130];
        put(&mut kill, 0, "Gm");
        kill[64..127].copy_from_slice(&high);
        kill[128..130].copy_from_slice(&250i16.to_le_bytes());
        s.world_kill_player(&kill);
    }

    #[test]
    fn a_demotion_clears_the_gm_flag() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let id = client(&mut s, "Old", 100);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.pp.gm = 1;
        apply_status(c, 80);
        assert_eq!((c.admin, c.pp.gm), (80, 1));
        apply_status(c, 50);
        assert_eq!((c.admin, c.pp.gm), (50, 0));
    }

    fn put(b: &mut [u8], o: usize, s: &str) {
        b[o..o + s.len()].copy_from_slice(s.as_bytes());
    }

    fn client(s: &mut Server, name: &str, admin: i16) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.admin = admin;
        let id = s.entity.add_client(c);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        id
    }

    fn kill(admin: i16) -> Vec<u8> {
        let mut b = vec![0u8; 130];
        put(&mut b, 0, "Gm");
        put(&mut b, 64, "Target");
        b[128..130].copy_from_slice(&admin.to_le_bytes());
        b
    }

    #[tokio::test(flavor = "current_thread")]
    async fn kill_player_needs_the_status_and_revoke_toggles() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let t = client(&mut s, "Target", 50);
        s.world_kill_player(&kill(40));
        assert!(s.entity.clients[&t].outbox.is_empty(), "too low a status");
        s.world_kill_player(&kill(50));
        let out = &s.entity.clients[&t].outbox;
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, OP_GMKill);
        assert_eq!(&out[0].1[..6], b"Target");
        // RevokeStruct { adminname, name, toggle }
        let mut r = vec![0u8; 129];
        put(&mut r, 0, "Gm");
        put(&mut r, 64, "Target");
        r[128] = 1;
        s.world_revoke(&r);
        assert!(s.entity.clients[&t].revoked);
        r[128] = 0;
        s.world_revoke(&r);
        assert!(!s.entity.clients[&t].revoked);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn zone_player_to_oneself_says_where_and_moves() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let t = client(&mut s, "Target", 0);
        let mut b = vec![0u8; 172];
        put(&mut b, 0, "target");
        put(&mut b, 67, "Target");
        put(&mut b, 131, "bazaar");
        s.world_zone_player(&b).await;
        let out = &s.entity.clients[&t].outbox;
        assert!(
            out.iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg),
            "the zoning message"
        );
        assert!(
            out.iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_RequestClientZoneChange),
            "the zone change request"
        );
    }
}
