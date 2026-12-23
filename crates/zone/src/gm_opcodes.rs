//! The GM client opcodes (zone/client_packet.cpp `Handle_OP_GM*`, client_process.cpp
//! `OPGMSummon`, worldserver.cpp `ServerOP_ZonePlayer`, `ServerOP_KillPlayer`, `ServerOP_GMGoto`).
//!
//! Every one that changes the game state first checks that the sender is a GM; a player who sends
//! it is told "Your account has been reported for hacking." and nothing happens (the POSSIBLE_HACK player
//! event is written as the C++ does). One check upstream leaves out is made here:
//! `OP_GMSearchCorpse` is refused for a player (the C++ lists any corpse to anyone who sends it).
//! `OP_GMNameChange`'s alternate form (`AltChangeName_Struct`, the name change token) renames as
//! upstream does (`ChangeFirstName`: `change_first_name`).
//!
//! Not ported: the `Anon` and `Admin` checks of a remote summon beyond those in the C++ text, the
//! `RemoveFromInstance` / `AssignToInstance` of a summon into an instance, and the become-NPC
//! restrictions (the flag is kept, the combat and loot rules it changes upstream are not).

use eq_rof2::ops::*;

use crate::Server;
use crate::client::ZoneMode;
use crate::log;
use crate::pod;
use crate::servertalk::{OP_GM_GOTO, OP_KICK_PLAYER, OP_KILL_PLAYER, OP_ZONE_STATUS};

const CHAT_WHITE: u32 = 0;
const CHAT_RED: u32 = 13;
/// AccountStatus::QuestTroupe
const STATUS_QUEST_TROUPE: i16 = 80;
/// string ids
const TOGGLE_ON: u32 = 13172;
const TOGGLE_OFF: u32 = 13173;
/// AppearanceType::NPCName
const APPEARANCE_NPC_NAME: u16 = 31;
/// ChangeNameResponse
const NAME_DENIED: i32 = 0;
const NAME_INELIGIBLE: i32 = -4;
const NAME_ACCEPTED: i32 = 1;

const REFUSED: &str = "Your account has been reported for hacking.";

/// A C string out of a fixed field
fn field(d: &[u8], off: usize, len: usize) -> Vec<u8> {
    let end = (off + len).min(d.len());
    let f = &d[off.min(end)..end];
    let n = f.iter().position(|&c| c == 0).unwrap_or(f.len());
    f[..n].to_vec()
}

/// `%` and `_` of a search text are not wildcards (and the escape character is itself): LIKE's default
/// escape is a backslash, which the SQL string escape then doubles.
fn like_escape(s: &str) -> String {
    let mut r = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            r.push('\\');
        }
        r.push(c);
    }
    r
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn put(d: &mut [u8], off: usize, len: usize, v: &[u8]) {
    let n = v.len().min(len - 1);
    d[off..off + len].fill(0);
    d[off..off + n].copy_from_slice(&v[..n]);
}

fn f32_at(d: &[u8], i: usize) -> f32 {
    f32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}

impl Server {
    /// The GM check every handler makes: false (and the player told) for a player
    /// Deviation: upstream trusts the character's GM flag alone; a flag without GM status (an old flag after
    /// a demotion) is refused here too.
    fn gm_only(&mut self, id: u16, used: &str) -> bool {
        let Some(c) = self.cl(id) else { return false };
        if c.get_gm() && c.admin >= STATUS_QUEST_TROUPE {
            return true;
        }
        c.message(CHAT_RED, REFUSED);
        // PlayerEvent::POSSIBLE_HACK
        if !used.is_empty() {
            self.pe_possible_hack(id, used);
        }
        false
    }

    /// Is the client `target` of a higher status than the GM `gm`? Then the GM is told so.
    fn outranked(&mut self, gm: u16, target: u16, what: &str, name: &[u8]) -> bool {
        let rank = |s: &Self, i: u16| s.entity.clients.get(&i).map(|c| c.admin);
        let (Some(mine), Some(theirs)) = (rank(self, gm), rank(self, target)) else {
            return false;
        };
        if theirs <= mine {
            return false;
        }
        if let Some(c) = self.cl(gm) {
            c.message(
                CHAT_RED,
                &format!(
                    "Your Status Level is not high enough to {what} {}",
                    text(name)
                ),
            );
        }
        true
    }

    /// EntityList::GetMob(name): a client, an NPC or a corpse by name
    pub(crate) fn mob_by_name(&self, name: &[u8]) -> Option<u16> {
        if let Some(i) = self.entity.by_name(name) {
            return Some(i);
        }
        if let Some(n) = self
            .entity
            .npcs
            .values()
            .find(|n| n.name.eq_ignore_ascii_case(name))
        {
            return Some(n.id);
        }
        self.entity
            .corpses
            .iter()
            .find(|(_, c)| pod::cstr(&c.spawn.spawn.name).eq_ignore_ascii_case(name))
            .map(|(i, _)| *i)
    }

    /// Handle_OP_GMToggle: /toggle turns the GM's incoming tells on or off
    pub(crate) fn handle_gm_toggle(&mut self, id: u16, d: &[u8]) {
        if d.len() != 68 {
            log!(
                Error,
                "Wrong size on OP_GMToggle. Got: {}, Expected: 68",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /toggle") {
            return;
        }
        let toggle = u32::from_le_bytes([d[64], d[65], d[66], d[67]]);
        let Some(c) = self.cl(id) else { return };
        match toggle {
            0 => {
                c.message_string(CHAT_WHITE, TOGGLE_OFF);
                c.tellsoff = true;
            }
            1 => {
                c.message_string(CHAT_WHITE, TOGGLE_ON);
                c.tellsoff = false;
            }
            _ => c.message(CHAT_WHITE, "Unknown value in /toggle packet."),
        }
        self.client_update_who(id, 0);
    }

    /// Handle_OP_GMHideMe: /hideme (SpawnAppearance_Struct, the parameter is 1 to show)
    pub(crate) async fn handle_gm_hide_me(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            log!(
                Error,
                "Wrong size: OP_GMHideMe, size=[{}], expected [8]",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /hideme") {
            return;
        }
        let parameter = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        if !self.set_hide_me(id, parameter == 0).await {
            self.gm_write_failed(id);
        }
    }

    /// Client::SetHideMe. False, and nothing changes, when the flag could not be stored: it would be
    /// gone at the next zone.
    pub(crate) async fn set_hide_me(&mut self, id: u16, flag: bool) -> bool {
        let hide_disables_tells = self.rules.b("Command:HideMeCommandDisablesTells");
        let Some(c) = self.cl(id) else { return false };
        let (account, admin) = (c.account_id, c.admin);
        let sql = format!(
            "UPDATE `{}` SET `hideme` = {} WHERE `id` = {account}",
            self.db.t("account"),
            u8::from(flag)
        );
        if !self.db.wrote(&sql).await {
            return false;
        }
        let Some(c) = self.cl(id) else { return false };
        c.gm_hide_me = flag;
        c.tellsoff = flag && hide_disables_tells;
        // players below this status lose sight of the client (or get it back)
        if flag {
            // Client::SetHideMe: `entity_list.RemoveFromTargets(this)`
            self.remove_from_targets(id, 0, false);
            let ds = eq_rof2::structs::emu::DeleteSpawn_Struct {
                spawn_id: u32::from(id),
                Decay: 0,
            };
            for (&cid, o) in self.entity.clients.iter_mut() {
                if cid != id && o.admin < admin {
                    o.queue_connected(OP_DeleteSpawn, eq_rof2::pod::bytes(&ds).to_vec());
                }
            }
        } else if let Some(spawn) = self
            .entity
            .clients
            .get(&id)
            .map(|c| pod::bytes(&c.fill_spawn_struct(false)).to_vec())
        {
            for (&cid, o) in self.entity.clients.iter_mut() {
                if cid != id && o.admin < admin {
                    o.queue_connected(OP_NewSpawn, spawn.clone());
                }
            }
        }
        self.client_update_who(id, 0);
        true
    }

    /// Handle_OP_GMLastName: /lastname (the decoded GMLastName_Struct: name, gmname, lastname)
    pub(crate) fn handle_gm_last_name(&mut self, id: u16, d: &[u8]) {
        if d.len() != 200 {
            log!(
                Error,
                "Wrong size on OP_GMLastName. Got: {}, Expected: 200",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /lastname") {
            return;
        }
        let name = field(d, 0, 64);
        let lastname = &d[128..192];
        // no terminator in the field: too long
        if !lastname.contains(&0) {
            if let Some(c) = self.cl(id) {
                c.message(
                    CHAT_RED,
                    "/LastName: New last name too long. Max length is 63.",
                );
            }
            return;
        }
        let new_last = field(d, 128, 64);
        match self.entity.by_name(&name) {
            Some(t) => self.change_last_name(t, &String::from_utf8_lossy(&new_last)),
            None => {
                if let Some(c) = self.cl(id) {
                    c.message(CHAT_RED, &format!("/LastName: {} not found", text(&name)));
                }
            }
        }
        let mut out = d.to_vec();
        for i in 0..4 {
            out[192 + 2 * i..194 + 2 * i].copy_from_slice(&1u16.to_le_bytes());
        }
        self.entity
            .queue_clients(Some(id), false, OP_GMLastName, &out);
    }

    /// Handle_OP_GMEmoteZone: /emote to the whole zone; ^ splits lines
    pub(crate) fn handle_gm_emote_zone(&mut self, id: u16, d: &[u8]) {
        if d.len() != 512 {
            log!(
                Error,
                "Wrong size: OP_GMEmoteZone, size=[{}], expected [512]",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /emote") {
            return;
        }
        let t = text(&field(d, 0, 512));
        let lines: Vec<&str> = if t.contains('^') {
            t.split('^').filter(|l| !l.is_empty()).collect()
        } else {
            vec![t.as_str()]
        };
        for l in lines {
            for c in self.entity.clients.values_mut() {
                c.message(CHAT_WHITE, l);
            }
        }
    }

    /// Handle_OP_GMKick: /kick a player here (the packet goes to them) or elsewhere (world)
    pub(crate) fn handle_gm_kick(&mut self, id: u16, d: &[u8]) {
        if d.len() != 129 {
            return;
        }
        if !self.gm_only(id, "Used /kick") {
            return;
        }
        let name = field(d, 0, 64);
        if let Some(t) = self.entity.by_name(&name) {
            // Deviation: a GM may not kick a higher status (upstream only checks that for a player in another zone)
            if self.outranked(id, t, "kick", &name) {
                return;
            }
            self.entity.queue_clients(Some(id), true, OP_GMKick, d);
            return;
        }
        if !self.world.connected() {
            if let Some(c) = self.cl(id) {
                c.message(CHAT_RED, "Error: World server disconnected");
            }
            return;
        }
        // ServerKickPlayer_Struct {adminname[64], adminrank, name[64], account_id}
        let mut b = vec![0u8; 134];
        put(&mut b, 0, 64, &field(d, 64, 64));
        let admin = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        b[64..66].copy_from_slice(&admin.to_le_bytes());
        put(&mut b, 66, 64, &name);
        self.world.send(OP_KICK_PLAYER, &b);
    }

    /// Handle_OP_GMKill: /kill a player (the packet goes to them), an NPC (dies) or by world
    pub(crate) async fn handle_gm_kill(&mut self, id: u16, d: &[u8]) {
        if d.len() != 129 {
            log!(
                Error,
                "Wrong size: OP_GMKill, size=[{}], expected [129]",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /kill") {
            return;
        }
        let name = field(d, 0, 64);
        if let Some(obj) = self.mob_by_name(&name) {
            if self.entity.clients.contains_key(&obj) {
                // Deviation: a GM may not kill a higher status (as for a player in another zone)
                if self.outranked(id, obj, "kill", &name) {
                    return;
                }
                self.entity.queue_clients(Some(id), true, OP_GMKill, d);
            } else if self.entity.npcs.contains_key(&obj) {
                self.gm_kill_npc(obj).await;
            }
            return;
        }
        if !self.world.connected() {
            if let Some(c) = self.cl(id) {
                c.message(CHAT_RED, "Error: World server disconnected");
            }
            return;
        }
        // ServerKillPlayer_Struct {gmname[64], target[64], admin}
        let mut b = vec![0u8; 130];
        put(&mut b, 0, 64, &field(d, 64, 64));
        put(&mut b, 64, 64, &name);
        let admin = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        b[128..130].copy_from_slice(&admin.to_le_bytes());
        self.world.send(OP_KILL_PLAYER, &b);
    }

    /// Mob::Kill
    async fn gm_kill_npc(&mut self, npc: u16) {
        let hp = self.entity.npcs.get(&npc).map_or(0, |n| n.current_hp);
        self.apply_spell_damage(0, npc, hp.max(0) + 20, 0xFFFF, true)
            .await;
    }

    /// Handle_OP_GMGoto: /goto a mob here, or ask world to find the player
    pub(crate) fn handle_gm_goto(&mut self, id: u16, d: &[u8]) {
        if d.len() != 152 {
            log!(
                Error,
                "Wrong size: OP_GMGoto, size=[{}], expected [152]",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /goto") {
            return;
        }
        let name = field(d, 0, 64);
        if let Some(t) = self.mob_by_name(&name) {
            let pos = self
                .entity
                .mob_ref(t)
                .map(|m| m.position)
                .or_else(|| self.entity.corpses.get(&t).map(|c| c.position));
            let (zone, inst) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id));
            if let Some(pos) = pos {
                self.zone_pc(id, zone, inst, pos, 0, ZoneMode::ZoneSolicited);
            }
            return;
        }
        if !self.world.connected() {
            if let Some(c) = self.cl(id) {
                c.message(CHAT_RED, "Error: World server disconnected.");
            }
            return;
        }
        // ServerGMGoto_Struct {myname[64], gotoname[64], admin}
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut b = vec![0u8; 130];
        put(&mut b, 0, 64, &c.name);
        put(&mut b, 64, 64, &name);
        b[128..130].copy_from_slice(&c.admin.to_le_bytes());
        self.world.send(OP_GM_GOTO, &b);
    }

    /// Handle_OP_GMSummon (OPGMSummon): /summon a corpse (anyone may, the corpse decides), or a
    /// mob or player (status 80 and up)
    pub(crate) async fn handle_gm_summon(&mut self, id: u16, d: &[u8]) {
        if d.len() != 152 {
            log!(
                Error,
                "Wrong size on OP_GMSummon. Got: {}, Expected: 152",
                d.len()
            );
            return;
        }
        let name = field(d, 0, 64);
        let st = self.mob_by_name(&name);
        if let Some(t) = st
            && self.entity.corpses.contains_key(&t)
        {
            // Corpse::Summon(this, false, true): the corpse must be within 100 units of the summoner
            self.summon_corpse(id, t, true).await;
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if c.admin < STATUS_QUEST_TROUPE {
            return;
        }
        let (my_admin, my_heading) = (c.admin, c.position[3]);
        let to = [f32_at(d, 140), f32_at(d, 136), f32_at(d, 144), my_heading];
        if let Some(t) = st {
            if let Some(c) = self.cl(id) {
                c.message(
                    CHAT_WHITE,
                    &format!(
                        "Local: Summoning {} to {}, {}, {}",
                        text(&name),
                        to[0],
                        to[1],
                        to[2]
                    ),
                );
            }
            if let Some(o) = self.entity.clients.get(&t) {
                if o.pp.anon != 1 || my_admin >= o.admin {
                    let (zone, inst) = self
                        .zone
                        .as_ref()
                        .map_or((0, 0), |z| (z.zone_id, z.instance_id));
                    self.zone_pc(t, zone, inst, to, 1, ZoneMode::ZoneSolicited);
                } else {
                    // GMMove to the GM's own place
                    let me = self.entity.clients[&id].position;
                    if let Some(o) = self.cl(t) {
                        o.position = me;
                    }
                }
            } else if self.entity.npcs.contains_key(&t) {
                let me = self.entity.clients[&id].position;
                self.gm_move_npc(t, me);
            }
            return;
        }
        // a name that ends in a digit is an NPC that is not here: not sent to world
        if name.last().is_some_and(u8::is_ascii_digit) {
            return;
        }
        if !self.world.connected() {
            if let Some(c) = self.cl(id) {
                c.message(CHAT_WHITE, "Error: World server disconnected");
            }
            return;
        }
        let (zone_short, inst) = self.zone.as_ref().map_or((String::new(), 0), |z| {
            (z.short_name.clone(), z.instance_id)
        });
        // ServerZonePlayer_Struct
        let mut szp: crate::structs::emu::ServerZonePlayer_Struct = pod::zeroed();
        pod::strn0cpy(&mut szp.adminname, &self.entity.clients[&id].name);
        szp.adminrank = my_admin;
        pod::strn0cpy(&mut szp.name, &name);
        pod::strn0cpy(&mut szp.zone, zone_short.as_bytes());
        szp.instance_id = inst;
        szp.x_pos = to[0];
        szp.y_pos = to[1];
        szp.z_pos = to[2];
        self.world
            .send(crate::servertalk::OP_ZONE_PLAYER, pod::bytes(&szp));
    }

    /// Handle_OP_GMFind: /find a mob in this zone
    pub(crate) fn handle_gm_find(&mut self, id: u16, d: &[u8]) {
        if d.len() != 152 {
            log!(
                Error,
                "Wrong size: OP_GMFind, size=[{}], expected [152]",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /find") {
            return;
        }
        let mut out = vec![0u8; 152];
        out[..128].copy_from_slice(&d[..128]);
        if let Some(t) = self.mob_by_name(&field(d, 0, 64)) {
            let pos = self
                .entity
                .mob_ref(t)
                .map(|m| m.position)
                .or_else(|| self.entity.corpses.get(&t).map(|c| c.position))
                .unwrap_or_default();
            let zone = self.zone.as_ref().map_or(0, |z| z.zone_id);
            out[128..132].copy_from_slice(&1u32.to_le_bytes());
            out[132..136].copy_from_slice(&zone.to_le_bytes());
            out[136..140].copy_from_slice(&pos[0].to_le_bytes());
            out[140..144].copy_from_slice(&pos[1].to_le_bytes());
            out[144..148].copy_from_slice(&pos[2].to_le_bytes());
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_GMFind, out);
        }
    }

    /// Handle_OP_GMServers: /servers asks world (it checks the status)
    pub(crate) fn handle_gm_servers(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        // ServerZoneStatus_Struct {name[64], admin}
        let mut b = vec![0u8; 66];
        put(&mut b, 0, 64, &c.name);
        b[64..66].copy_from_slice(&c.admin.to_le_bytes());
        self.world.send(OP_ZONE_STATUS, &b);
    }

    /// Handle_OP_GMBecomeNPC: a GM turns a client into an NPC-like one
    pub(crate) fn handle_gm_become_npc(&mut self, id: u16, d: &[u8]) {
        if !self.gm_only(id, "Used /becomenpc when they shouldn't be able to") {
            return;
        }
        if d.len() != 8 {
            log!(
                Error,
                "Wrong size: OP_GMBecomeNPC, size=[{}], expected [8]",
                d.len()
            );
            return;
        }
        let tid = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let maxlevel = i32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        let Some(t) = (tid <= u32::from(u16::MAX))
            .then_some(tid as u16)
            .filter(|t| self.entity.clients.contains_key(t))
        else {
            return;
        };
        let c = self.cl(t).unwrap();
        c.queue(OP_GMBecomeNPC, d.to_vec());
        if c.get_gm() {
            c.gminvul = false;
            c.gm_hide_me = false;
            c.pp.gm = 0;
        }
        c.become_npc = Some(maxlevel);
        c.message_string(CHAT_WHITE, TOGGLE_OFF);
        c.tellsoff = true;
        self.send_appearance(t, APPEARANCE_NPC_NAME, 1, true);
        self.client_update_who(t, 0);
    }

    /// Handle_OP_GMDelCorpse: /delcorpse
    pub(crate) async fn handle_gm_del_corpse(&mut self, id: u16, d: &[u8]) {
        if d.len() != 129 {
            return;
        }
        if !self.gm_only(id, "Used /delcorpse") {
            return;
        }
        let name = field(d, 0, 64);
        let Some(t) = self.mob_by_name(&name) else {
            return;
        };
        if !self.entity.corpses.contains_key(&t) {
            return;
        }
        if self
            .entity
            .corpses
            .get(&t)
            .is_some_and(|c| c.player.is_some())
        {
            self.delete_player_corpse(t).await;
        } else {
            self.remove_entity(t, Some(1));
        }
        if let Some(c) = self.cl(id) {
            c.message(CHAT_RED, &format!("Corpse {} deleted.", text(&name)));
        }
    }

    /// Handle_OP_GMSearchCorpse: /searchcorpse lists up to ten player corpses in a popup
    pub(crate) async fn handle_gm_search_corpse(&mut self, id: u16, d: &[u8]) {
        const MAX_RESULTS: usize = 10;
        if d.len() < 132 {
            return;
        }
        if !self.gm_only(id, "") {
            return;
        }
        let name = text(&field(d, 64, 64));
        if !self.gm_saves_written(id).await {
            return;
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT `charname`, `zone_id`, `x`, `y`, `z`, `heading`, UNIX_TIMESTAMP(`time_of_death`), `is_rezzed`, `is_buried` FROM `{}` WHERE `charname` LIKE '%{}%' ORDER BY `charname` LIMIT {MAX_RESULTS}",
                self.db.t("character_corpses"),
                eq_db_repos::escape(&like_escape(&name))
            ))
            .await;
        let cell = |r: &Vec<Option<Vec<u8>>>, i: usize| {
            r.get(i)
                .and_then(|c| c.as_ref())
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default()
        };
        if rows.is_empty() {
            if let Some(c) = self.cl(id) {
                c.message(
                    CHAT_WHITE,
                    &format!("No corpses were found matching '{name}'."),
                );
            }
            return;
        }
        let summary = if rows.len() == MAX_RESULTS {
            "Your search found too many results; some are not displayed.".to_string()
        } else {
            format!(
                "{} Corpse{} were found matching '{name}'.",
                rows.len(),
                if rows.len() != 1 { "s" } else { "" }
            )
        };
        let mut html = String::from(
            "<table><tr><td>Name</td><td>Zone</td><td>Position</td><td>Date</td><td>Resurrected</td><td>Buried</td></tr>",
        );
        for r in &rows {
            let zone_id: u32 = cell(r, 1).parse().unwrap_or(0);
            let zone = self.store.zone_long_name(zone_id).unwrap_or_default();
            let yn = |s: String| {
                if s != "0" && !s.is_empty() {
                    "<c \"#228B22\">Y</c>"
                } else {
                    "<c \"#FF0000\">N</c>"
                }
            };
            let f = |i: usize| cell(r, i).parse::<f64>().unwrap_or(0.0);
            html += &format!(
                "<tr><td>{}</td><td>{} ({})</td><td>{:.2}, {:.2}, {:.2}, {:.2}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                cell(r, 0),
                zone,
                zone_id,
                f(2),
                f(3),
                f(4),
                f(5),
                cell(r, 6),
                yn(cell(r, 7)),
                yn(cell(r, 8))
            );
        }
        html += "</table>";
        if let Some(c) = self.cl(id) {
            c.message(CHAT_WHITE, &summary);
        }
        self.send_popup(id, "Corpses", &html);
    }

    /// Handle_OP_GMNameChange: /name (a GM renames a player), and the name change token's form
    pub(crate) async fn handle_gm_name_change(&mut self, id: u16, d: &[u8]) {
        if d.len() == 132 {
            // AltChangeName_Struct {new_name[64], old_name[64], response_code}: the name change token
            // (IsNameChangeAllowed, ChangeFirstName, ClearNameChange)
            let code = if !self.is_name_change_allowed(id).await {
                NAME_INELIGIBLE
            } else if Box::pin(self.change_first_name(id, id, &text(&field(d, 0, 64)))).await {
                self.clear_name_change(id).await;
                NAME_ACCEPTED
            } else {
                NAME_DENIED
            };
            let mut out = d.to_vec();
            out[128..132].copy_from_slice(&code.to_le_bytes());
            if let Some(c) = self.cl(id) {
                c.queue(OP_GMNameChange, out);
            }
            return;
        }
        if d.len() != 196 {
            log!(
                Error,
                "Wrong size: OP_GMNameChange, size=[{}], expected [196]",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /name") {
            return;
        }
        let (old, new) = (field(d, 0, 64), field(d, 128, 64));
        let (old_s, new_s) = (text(&old), text(&new));
        let t = self.entity.by_name(&old);
        let used = self.is_name_used(&new_s).await;
        let Some(t) = t else {
            if let Some(c) = self.cl(id) {
                c.message(
                    CHAT_RED,
                    &format!("{old_s} not found for name change. Operation failed!"),
                );
            }
            return;
        };
        if new.is_empty() || new.len() > 63 || !d[128..192].contains(&0) {
            if let Some(c) = self.cl(id) {
                c.message(
                    CHAT_RED,
                    &format!("Invalid number of characters in new name '{new_s}'."),
                );
            }
            return;
        }
        if used {
            if let Some(c) = self.cl(id) {
                c.message(
                    CHAT_RED,
                    &format!("{new_s} is already in use. Operation failed!"),
                );
            }
            return;
        }
        let esc = eq_db_repos::escape;
        let _ = self
            .db
            .raw_ok(&format!(
                "UPDATE `{}` SET `name` = '{}' WHERE `name` = '{}'",
                self.db.t("character_data"),
                esc(&new_s),
                esc(&old_s)
            ))
            .await;
        if let Some(c) = self.cl(t) {
            c.name = new.clone();
            pod::strn0cpy(&mut c.pp.name, &new);
        }
        Box::pin(self.client_save(t, 0)).await;
        if d[192] == 1 {
            let _ = self
                .db
                .raw_ok(&format!(
                    // Database::AddToNameFilter
                    "INSERT INTO `{}` (`name`) VALUES ('{}')",
                    self.db.t("name_filter"),
                    esc(&old_s)
                ))
                .await;
        }
        let mut out = d.to_vec();
        out[193..196].fill(1);
        self.entity
            .queue_clients(Some(id), true, OP_GMNameChange, &out);
        self.client_update_who(t, 0);
    }

    /// Database::IsNameUsed
    pub(crate) async fn is_name_used(&self, name: &str) -> bool {
        // with Bots:Enabled a bot's name is a used name
        if self.rules.b("Bots:Enabled")
            && !self
                .db
                .raw(&format!(
                    "SELECT `bot_id` FROM `{}` WHERE `name` = '{}' LIMIT 1",
                    self.db.t("bot_data"),
                    eq_db_repos::escape(name)
                ))
                .await
                .is_empty()
        {
            return true;
        }
        !self
            .db
            .raw(&format!(
                "SELECT `id` FROM `{}` WHERE `name` = '{}' LIMIT 1",
                self.db.t("character_data"),
                eq_db_repos::escape(name)
            ))
            .await
            .is_empty()
    }

    /// Handle_OP_GMZoneRequest: /zone asks where a zone's safe point is
    pub(crate) fn handle_gm_zone_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 88 {
            log!(
                Error,
                "Wrong size on OP_GMZoneRequest. Got: {}, Expected: 88",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /zone") {
            return;
        }
        let asked = u32::from_le_bytes([d[64], d[65], d[66], d[67]]);
        let zone_id = if asked == 0 {
            self.entity
                .clients
                .get(&id)
                .map_or(0, |c| u32::from(c.zonesummon_id))
        } else {
            asked
        } & 0xFFFF;
        let safe = self
            .store
            .zone_with_fallback(&self.rules, zone_id, 0)
            .map(|z| [z.safe_x, z.safe_y, z.safe_z, z.safe_heading]);
        let mut out = vec![0u8; 88];
        let name = self.entity.clients.get(&id).map(|c| c.name.clone());
        put(&mut out, 0, 64, &name.unwrap_or_default());
        out[64..68].copy_from_slice(&asked.to_le_bytes());
        let (p, success) = match safe {
            Some(p) => (p, 1u32),
            None => ([-1.0, -1.0, -1.0, 0.0], 0),
        };
        for (i, v) in p.iter().enumerate() {
            out[68 + 4 * i..72 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        out[84..88].copy_from_slice(&success.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_GMZoneRequest, out);
        }
    }

    /// Handle_OP_GMZoneRequest2: /zone to a zone's safe coordinates
    pub(crate) fn handle_gm_zone_request2(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            log!(
                Error,
                "OP size error: OP_GMZoneRequest2 expected:[4] got:[{}]",
                d.len()
            );
            return;
        }
        if !self.gm_only(id, "Used /zone") {
            return;
        }
        let zone = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        self.zone_pc(
            id,
            zone & 0xFFFF,
            0,
            [0.0; 4],
            0,
            ZoneMode::ZoneToSafeCoords,
        );
    }

    // ---- what world tells a zone ----
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::ClientState;
    use crate::itest::{dead_db, server};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn setup() -> (Server, u16, u16) {
        let (mut s, _rx) = server(0, dead_db(), vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
        ));
        let a = s.client_new("127.0.0.1:1".parse().unwrap());
        let b = s.client_new("127.0.0.1:2".parse().unwrap());
        for (id, name) in [(a, "Gmguy"), (b, "Player")] {
            let c = s.cl(id).unwrap();
            c.client_state = ClientState::Connected;
            c.name = name.as_bytes().to_vec();
            c.outbox.clear();
        }
        (s, a, b)
    }

    fn make_gm(s: &mut Server, id: u16) {
        let c = s.cl(id).unwrap();
        c.pp.gm = 1;
        c.admin = 200;
    }

    fn sent(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        let c = s.cl(id).unwrap();
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut c.outbox)
            .into_iter()
            .partition(|(o, _)| *o == op);
        c.outbox = rest;
        mine.into_iter().map(|(_, d)| d).collect()
    }

    fn has(m: &[Vec<u8>], what: &[u8]) -> bool {
        m.iter().any(|b| b.windows(what.len()).any(|w| w == what))
    }

    fn name_packet(len: usize, name: &str, gm: &str) -> Vec<u8> {
        let mut d = vec![0u8; len];
        put(&mut d, 0, 64, name.as_bytes());
        if len >= 128 {
            put(&mut d, 64, 64, gm.as_bytes());
        }
        d
    }

    fn orc(s: &mut Server, at: [f32; 4]) -> u16 {
        let t = NpcType {
            name: "an_orc".into(),
            level: 5,
            max_hp: 10,
            current_hp: 10,
            ..Default::default()
        };
        let id = s.add_npc(Npc::new(Arc::new(t), 0, at, None));
        s.entity.npcs.get_mut(&id).unwrap().position = at;
        // the zone made the name unique (an_orc00): the tests look it up by this one
        s.entity.npcs.get_mut(&id).unwrap().name = b"an_orc".to_vec();
        id
    }

    /// A player who sends any GM-only packet is told so and nothing happens.
    #[tokio::test]
    async fn a_player_is_refused_every_gm_opcode() {
        let (mut s, a, b) = setup();
        let target = orc(&mut s, [1.0, 1.0, 0.0, 0.0]);
        s.cl(a).unwrap().outbox.clear();
        s.cl(b).unwrap().outbox.clear();
        let refused = |s: &mut Server| {
            let m = sent(s, a, OP_SpecialMesg);
            assert!(has(&m, REFUSED.as_bytes()), "told: {m:?}");
            assert!(s.cl(b).unwrap().outbox.is_empty(), "nobody else heard");
            s.cl(a).unwrap().outbox.clear();
        };
        s.handle_gm_toggle(a, &[0u8; 68]);
        refused(&mut s);
        assert!(!s.cl(a).unwrap().tellsoff);
        s.handle_gm_hide_me(a, &[0u8; 8]).await;
        refused(&mut s);
        assert!(!s.cl(a).unwrap().gm_hide_me);
        s.handle_gm_last_name(a, &name_packet(200, "Player", "Gmguy"));
        refused(&mut s);
        assert!(s.cl(b).unwrap().lastname.is_empty());
        let mut emote = vec![0u8; 512];
        emote[..5].copy_from_slice(b"hello");
        s.handle_gm_emote_zone(a, &emote);
        refused(&mut s);
        s.handle_gm_kick(a, &name_packet(129, "Player", "Gmguy"));
        refused(&mut s);
        s.handle_gm_kill(a, &name_packet(129, "an_orc", "Gmguy"))
            .await;
        refused(&mut s);
        assert!(s.entity.npcs.contains_key(&target) && s.entity.npcs[&target].current_hp > 0);
        s.handle_gm_goto(a, &name_packet(152, "Player", "Gmguy"));
        refused(&mut s);
        assert!(sent(&mut s, a, OP_RequestClientZoneChange).is_empty());
        s.handle_gm_find(a, &name_packet(152, "Player", "Gmguy"));
        refused(&mut s);
        let mut bn = vec![0u8; 8];
        bn[..4].copy_from_slice(&u32::from(b).to_le_bytes());
        s.handle_gm_become_npc(a, &bn);
        refused(&mut s);
        assert!(s.cl(b).unwrap().become_npc.is_none());
        s.handle_gm_del_corpse(a, &name_packet(129, "Player's_corpse", "Gmguy"))
            .await;
        refused(&mut s);
        s.handle_gm_search_corpse(a, &name_packet(132, "x", "Gmguy"))
            .await;
        refused(&mut s);
        let mut nc = name_packet(196, "Player", "Gmguy");
        put(&mut nc, 128, 64, b"Renamed");
        s.handle_gm_name_change(a, &nc).await;
        refused(&mut s);
        assert_eq!(s.cl(b).unwrap().name, b"Player");
        s.handle_gm_zone_request(a, &[0u8; 88]);
        refused(&mut s);
        s.handle_gm_zone_request2(a, &2u32.to_le_bytes());
        refused(&mut s);
        assert!(sent(&mut s, a, OP_RequestClientZoneChange).is_empty());
        // /servers is world's to refuse; a summon of a mob needs status 80
        s.handle_gm_summon(a, &name_packet(152, "an_orc", "Gmguy"))
            .await;
        assert!(s.cl(a).unwrap().outbox.is_empty());
        assert_eq!(s.entity.npcs[&target].position, [1.0, 1.0, 0.0, 0.0]);
    }

    #[tokio::test]
    async fn gm_packets_of_the_wrong_size_are_ignored_even_from_a_gm() {
        let (mut s, a, b) = setup();
        make_gm(&mut s, a);
        s.handle_gm_toggle(a, &[0; 10]);
        s.handle_gm_hide_me(a, &[0; 3]).await;
        s.handle_gm_last_name(a, &[0; 10]);
        s.handle_gm_emote_zone(a, &[0; 10]);
        s.handle_gm_kick(a, &[0; 10]);
        s.handle_gm_kill(a, &[0; 10]).await;
        s.handle_gm_goto(a, &[0; 10]);
        s.handle_gm_find(a, &[0; 10]);
        s.handle_gm_become_npc(a, &[0; 3]);
        s.handle_gm_del_corpse(a, &[0; 10]).await;
        s.handle_gm_name_change(a, &[0; 10]).await;
        s.handle_gm_zone_request(a, &[0; 10]);
        s.handle_gm_zone_request2(a, &[0; 2]);
        assert!(s.cl(a).unwrap().outbox.is_empty());
        assert!(s.cl(b).unwrap().outbox.is_empty());
    }

    #[tokio::test]
    async fn a_gm_toggles_hides_renames_and_speaks_to_the_zone() {
        let (mut s, a, b) = setup();
        make_gm(&mut s, a);
        // /toggle
        let mut t = vec![0u8; 68];
        s.handle_gm_toggle(a, &t);
        assert!(s.cl(a).unwrap().tellsoff);
        t[64] = 1;
        s.handle_gm_toggle(a, &t);
        assert!(!s.cl(a).unwrap().tellsoff);
        s.cl(a).unwrap().outbox.clear();
        // /hideme (parameter 0 = hide)
        s.handle_gm_hide_me(a, &[0u8; 8]).await;
        assert!(s.cl(a).unwrap().gm_hide_me);
        assert_eq!(
            sent(&mut s, b, OP_DeleteSpawn).len(),
            1,
            "the player stops seeing the GM"
        );
        let mut show = vec![0u8; 8];
        show[4] = 1;
        s.handle_gm_hide_me(a, &show).await;
        assert!(!s.cl(a).unwrap().gm_hide_me);
        assert_eq!(sent(&mut s, b, OP_NewSpawn).len(), 1, "and sees them again");
        // /lastname
        let mut ln = name_packet(200, "Player", "Gmguy");
        put(&mut ln, 128, 64, b"Smith");
        s.handle_gm_last_name(a, &ln);
        assert_eq!(s.cl(b).unwrap().lastname, b"Smith");
        assert!(
            !sent(&mut s, b, OP_GMLastName).is_empty(),
            "everyone is told"
        );
        let mut missing = name_packet(200, "Nobody", "Gmguy");
        put(&mut missing, 128, 64, b"X");
        s.cl(a).unwrap().outbox.clear();
        s.handle_gm_last_name(a, &missing);
        assert!(has(
            &sent(&mut s, a, OP_SpecialMesg),
            b"/LastName: Nobody not found"
        ));
        // /emote: lines split at ^
        let mut e = vec![0u8; 512];
        e[..8].copy_from_slice(b"one^two^");
        s.cl(b).unwrap().outbox.clear();
        s.handle_gm_emote_zone(a, &e);
        let m = sent(&mut s, b, OP_SpecialMesg);
        assert_eq!(m.len(), 2);
        assert!(has(&m, b"one") && has(&m, b"two"));
        // /kick of a player here: the packet goes to them (not back to the GM)
        s.cl(a).unwrap().outbox.clear();
        s.handle_gm_kick(a, &name_packet(129, "Player", "Gmguy"));
        assert_eq!(sent(&mut s, b, OP_GMKick).len(), 1);
        assert!(s.cl(a).unwrap().outbox.is_empty());
        // /find
        let npc = orc(&mut s, [7.0, 8.0, 9.0, 0.0]);
        s.cl(a).unwrap().outbox.clear();
        s.handle_gm_find(a, &name_packet(152, "an_orc", "Gmguy"));
        let f = sent(&mut s, a, OP_GMFind);
        assert_eq!(f.len(), 1);
        assert_eq!(
            u32::from_le_bytes(f[0][128..132].try_into().unwrap()),
            1,
            "found"
        );
        assert_eq!(f32_at(&f[0], 136), 7.0);
        assert_eq!(f32_at(&f[0], 140), 8.0);
        s.handle_gm_find(a, &name_packet(152, "nobody_here", "Gmguy"));
        let f = sent(&mut s, a, OP_GMFind);
        assert_eq!(
            u32::from_le_bytes(f[0][128..132].try_into().unwrap()),
            0,
            "not found"
        );
        // /goto a mob here
        s.handle_gm_goto(a, &name_packet(152, "an_orc", "Gmguy"));
        let z = sent(&mut s, a, OP_RequestClientZoneChange);
        assert_eq!(z.len(), 1);
        assert_eq!(f32_at(&z[0], 4), 8.0, "y");
        assert_eq!(f32_at(&z[0], 8), 7.0, "x");
        // /kill an NPC
        s.handle_gm_kill(a, &name_packet(129, "an_orc", "Gmguy"))
            .await;
        assert!(!s.entity.npcs.contains_key(&npc) || s.entity.npcs[&npc].current_hp <= 0);
    }

    #[tokio::test]
    async fn become_npc_summon_and_zone_requests() {
        let (mut s, a, b) = setup();
        make_gm(&mut s, a);
        make_gm(&mut s, b);
        s.cl(b).unwrap().admin = 80;
        // /becomenpc on another GM: no longer one, the packet and appearance go out
        let mut bn = vec![0u8; 8];
        bn[..4].copy_from_slice(&u32::from(b).to_le_bytes());
        bn[4..].copy_from_slice(&30i32.to_le_bytes());
        s.handle_gm_become_npc(a, &bn);
        assert_eq!(s.cl(b).unwrap().become_npc, Some(30));
        assert_eq!(s.cl(b).unwrap().pp.gm, 0);
        assert!(s.cl(b).unwrap().tellsoff);
        assert_eq!(sent(&mut s, b, OP_GMBecomeNPC).len(), 1);
        // /summon: a status under 80 is ignored, 80 and up moves the player to the packet's place
        let npc = orc(&mut s, [50.0, 50.0, 0.0, 0.0]);
        s.cl(a).unwrap().admin = 70;
        let mut sm = name_packet(152, "Player", "Gmguy");
        sm[136..140].copy_from_slice(&1.0f32.to_le_bytes());
        sm[140..144].copy_from_slice(&2.0f32.to_le_bytes());
        sm[144..148].copy_from_slice(&3.0f32.to_le_bytes());
        s.cl(b).unwrap().outbox.clear();
        s.handle_gm_summon(a, &sm).await;
        assert!(
            sent(&mut s, b, OP_RequestClientZoneChange).is_empty(),
            "status 70 may not"
        );
        s.cl(a).unwrap().admin = 100;
        s.handle_gm_summon(a, &sm).await;
        let z = sent(&mut s, b, OP_RequestClientZoneChange);
        assert_eq!(z.len(), 1);
        assert_eq!(f32_at(&z[0], 4), 1.0, "y");
        assert_eq!(f32_at(&z[0], 8), 2.0, "x");
        // an NPC comes to the GM
        s.cl(a).unwrap().position = [5.0, 6.0, 7.0, 0.0];
        s.handle_gm_summon(a, &name_packet(152, "an_orc", "Gmguy"))
            .await;
        assert_eq!(s.entity.npcs[&npc].position[..3], [5.0, 6.0, 7.0]);
        // /zone: the safe point of a zone and the zone to the safe coordinates
        let mut zr = vec![0u8; 88];
        zr[64..68].copy_from_slice(&2u32.to_le_bytes());
        s.cl(a).unwrap().outbox.clear();
        s.handle_gm_zone_request(a, &zr);
        let r = sent(&mut s, a, OP_GMZoneRequest);
        assert_eq!(r.len(), 1);
        assert_eq!(
            u32::from_le_bytes(r[0][84..88].try_into().unwrap()),
            1,
            "qeynos2 is a zone"
        );
        zr[64..68].copy_from_slice(&60000u32.to_le_bytes());
        s.handle_gm_zone_request(a, &zr);
        let r = sent(&mut s, a, OP_GMZoneRequest);
        assert_eq!(
            u32::from_le_bytes(r[0][84..88].try_into().unwrap()),
            0,
            "no such zone"
        );
        s.handle_gm_zone_request2(a, &2u32.to_le_bytes());
        assert_eq!(sent(&mut s, a, OP_RequestClientZoneChange).len(), 1);
    }

    #[tokio::test]
    async fn world_summons_kills_and_goto_find_a_player_here_and_refuse_a_lower_rank() {
        let (mut s, a, b) = setup();
        make_gm(&mut s, a);
        // ServerOP_ZonePlayer of Player to qeynos2
        let mut szp: crate::structs::emu::ServerZonePlayer_Struct = pod::zeroed();
        pod::strn0cpy(&mut szp.adminname, b"Gmguy");
        szp.adminrank = 200;
        pod::strn0cpy(&mut szp.name, b"Player");
        pod::strn0cpy(&mut szp.zone, b"qeytoqrg");
        szp.x_pos = 4.0;
        szp.y_pos = 5.0;
        szp.z_pos = 6.0;
        s.world_zone_player(pod::bytes(&szp)).await;
        assert_eq!(sent(&mut s, b, OP_RequestClientZoneChange).len(), 1);
        s.cl(b).unwrap().outbox.clear();
        // an unknown name does nothing
        pod::strn0cpy(&mut szp.name, b"Nobody");
        s.world_zone_player(pod::bytes(&szp)).await;
        assert!(s.cl(b).unwrap().outbox.is_empty());
        // ServerOP_KillPlayer: a rank under the victim's does not kill
        s.cl(b).unwrap().admin = 250;
        let mut k = vec![0u8; 130];
        put(&mut k, 0, 64, b"Gmguy");
        put(&mut k, 64, 64, b"Player");
        k[128..130].copy_from_slice(&200i16.to_le_bytes());
        s.world_kill_player(&k);
        assert!(
            !s.cl(b).unwrap().combat.dead,
            "a lower rank cannot kill a higher one"
        );
        // a wrong size is ignored
        s.world_gm_goto(&[0; 5]);
        s.world_kill_player(&[0; 5]);
    }

    /// `/summon` of a player's own corpse needs it within 100 units (Corpse::Summon(c, false, true)): a
    /// corpse across the zone stays where it is
    #[tokio::test]
    async fn summoning_a_corpse_needs_it_within_a_hundred_units() {
        use crate::death::Corpse;
        use crate::player_corpse::PlayerCorpseData;
        let (mut s, _a, b) = setup();
        let cid = 7;
        s.cl(b).unwrap().character_id = cid;
        s.cl(b).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        let corpse = Corpse {
            position: [500.0, 0.0, 0.0, 0.0],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(20, 0),
            player: Some(PlayerCorpseData::for_test(cid, b"Player")),
        };
        let id = s.add_player_corpse(corpse, None);
        let name = crate::pod::cstr(&s.entity.corpses[&id].spawn.spawn.name);
        let name = String::from_utf8_lossy(&name).into_owned();
        // a player (no GM flag) asks for it from 500 units away: refused
        s.handle_gm_summon(b, &name_packet(152, &name, "Player"))
            .await;
        assert_eq!(s.entity.corpses[&id].position[0], 500.0);
        // and from 50 units it comes
        s.entity.corpses.get_mut(&id).unwrap().position[0] = 50.0;
        s.handle_gm_summon(b, &name_packet(152, &name, "Player"))
            .await;
        assert_eq!(s.entity.corpses[&id].position[0], 0.0);
    }

    /// `Corpse::Summon` (corpse.cpp:1993): a member of the raid the owner consented can summon the corpse. Before, the
    /// raid was never looked at and the summon was refused.
    #[tokio::test]
    async fn a_member_of_the_consented_raid_can_summon_a_corpse() {
        use crate::death::Corpse;
        use crate::player_corpse::PlayerCorpseData;
        let (mut s, _a, b) = setup();
        s.cl(b).unwrap().character_id = 8;
        s.cl(b).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        let mut data = PlayerCorpseData::for_test(7, b"Owner");
        data.consent_raid = 5;
        let corpse = Corpse {
            position: [50.0, 0.0, 0.0, 0.0],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(20, 0),
            player: Some(data),
        };
        let id = s.add_player_corpse(corpse, None);
        assert!(!s.summon_corpse(b, id, true).await, "not in the raid");
        let mut r = crate::raids::Raid::new(5, "Player");
        r.members.push(crate::raids::RaidMember {
            name: "Player".into(),
            ..Default::default()
        });
        s.raids.raids.insert(5, r);
        assert!(s.summon_corpse(b, id, true).await, "in the raid");
        assert_eq!(s.entity.corpses[&id].position[0], 0.0);
    }

    /// the GM flag alone (an old flag, the account since demoted) is not enough: status 80 is needed too
    #[tokio::test]
    async fn the_gm_flag_without_gm_status_is_refused() {
        let (mut s, a, _b) = setup();
        let c = s.cl(a).unwrap();
        c.pp.gm = 1;
        c.admin = 70;
        s.handle_gm_toggle(a, &[0u8; 68]);
        let told = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .any(|(_, d)| d.windows(REFUSED.len()).any(|w| w == REFUSED.as_bytes()));
        assert!(told, "a flag without status is refused");
        assert!(!s.cl(a).unwrap().tellsoff);
        // status 80 with the flag works
        s.cl(a).unwrap().admin = 80;
        s.cl(a).unwrap().outbox.clear();
        s.handle_gm_toggle(a, &[0u8; 68]);
        assert!(s.cl(a).unwrap().tellsoff);
    }

    /// /kill of a player here sends OP_GMKill (their client kills itself, as upstream); of one not here
    /// asks world with a ServerOP_KillPlayer carrying the GM's status; a player may not
    #[tokio::test]
    async fn gm_kill_reaches_the_victim_here_and_world_otherwise() {
        let (mut s, a, b) = setup();
        make_gm(&mut s, a);
        // not a GM: nothing goes out
        s.handle_gm_kill(b, &name_packet(129, "Gmguy", "Player"))
            .await;
        assert!(sent(&mut s, a, OP_GMKill).is_empty());
        // a GM, the victim here
        s.handle_gm_kill(a, &name_packet(129, "Player", "Gmguy"))
            .await;
        let got = sent(&mut s, b, OP_GMKill);
        assert_eq!(got.len(), 1);
        assert_eq!(&got[0][..6], b"Player");
        assert!(
            sent(&mut s, a, OP_GMKill).is_empty(),
            "not back to the sender"
        );
        // a victim that is not here: world is asked
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        s.handle_gm_kill(a, &name_packet(129, "Faraway", "Gmguy"))
            .await;
        let frame = rx.try_recv().expect("a ServerOP_KillPlayer");
        assert_eq!(u16::from_le_bytes([frame[9], frame[10]]), OP_KILL_PLAYER);
        let body = &frame[11..];
        assert_eq!(&body[..6], b"Gmguy\0");
        assert_eq!(&body[64..71], b"Faraway");
        assert_eq!(i16::from_le_bytes([body[128], body[129]]), 200);
    }

    #[test]
    fn like_wildcards_of_a_search_are_escaped() {
        assert_eq!(like_escape("a_b%c\\d"), "a\\_b\\%c\\\\d");
        assert_eq!(like_escape("plain"), "plain");
    }

    /// a GM cannot kick or kill a GM of a higher status in the zone; an equal one can
    #[tokio::test]
    async fn a_gm_cannot_kick_or_kill_a_higher_status_here() {
        let (mut s, a, b) = setup();
        make_gm(&mut s, a);
        s.cl(a).unwrap().admin = 100;
        s.cl(b).unwrap().admin = 200;
        s.handle_gm_kick(a, &name_packet(129, "Player", "Gmguy"));
        s.handle_gm_kill(a, &name_packet(129, "Player", "Gmguy"))
            .await;
        assert!(sent(&mut s, b, OP_GMKick).is_empty());
        assert!(sent(&mut s, b, OP_GMKill).is_empty());
        let told = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .filter(|(_, d)| d.windows(18).any(|w| w == b"not high enough to"))
            .count();
        assert_eq!(told, 2, "the GM is told twice");
        // an equal status goes through
        s.cl(b).unwrap().admin = 100;
        s.handle_gm_kick(a, &name_packet(129, "Player", "Gmguy"));
        s.handle_gm_kill(a, &name_packet(129, "Player", "Gmguy"))
            .await;
        assert_eq!(sent(&mut s, b, OP_GMKick).len(), 1);
        assert_eq!(sent(&mut s, b, OP_GMKill).len(), 1);
    }

    /// `#set hide_me` is `Client::SetHideMe` (client.cpp:4022), like `#hideme`: off shows the GM again. Before, the
    /// players did not see the GM until one of them zoned.
    #[tokio::test]
    async fn set_hide_me_off_shows_the_gm_again() {
        let (mut s, a, b) = setup();
        make_gm(&mut s, a);
        for id in [a, b] {
            s.cl(id).unwrap().conn_state = crate::client::ConnState::ClientConnectFinished;
        }
        s.command_dispatch(a, b"#set hide_me on", true).await;
        sent(&mut s, b, OP_NewSpawn);
        s.command_dispatch(a, b"#set hide_me off", true).await;
        assert_eq!(sent(&mut s, b, OP_NewSpawn).len(), 1);
    }
}
