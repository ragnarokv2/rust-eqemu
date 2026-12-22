//! LoginServer / LoginServerList (world/login_server.cpp, login_server_list.cpp): world as a
//! servertalk client of each configured loginserver.

use tokio::sync::mpsc::UnboundedSender;

use crate::config::LoginConfig;
use crate::ops;
use crate::pod::{cstr, read, read_padded, set_cstr, size, to_vec, zeroed};
use crate::structs::emu::*;
use crate::text::{cstr_at, lossy};
use crate::timer::Timer;
use crate::world::World;

/// EQEMU_PROTOCOL_VERSION / LOGIN_VERSION (common/version.h)
pub const PROTOCOL_VERSION: &str = "0.3.10";
pub const LOGIN_VERSION: &str = "0.8.0";

const STATUS_SUCCESS: i8 = 1;
const STATUS_WORLD_UNAVAIL: i8 = 0;
const STATUS_SUSPENDED: i8 = -1;
const STATUS_BANNED: i8 = -2;
const STATUS_AT_CAPACITY: i8 = -3;
const STATUS_ALREADY_ONLINE: i8 = -4;

#[derive(Debug)]
pub struct LoginServer {
    pub cfg: LoginConfig,
    pub tx: Option<UnboundedSender<Vec<u8>>>,
    pub can_account_update: bool,
    /// m_statusupdate_timer: created on connect
    pub status_timer: Option<Timer>,
    /// ProcessLSFatalError releases the client: the link is given up
    pub dead: bool,
}

impl LoginServer {
    pub fn new(cfg: &LoginConfig) -> Self {
        LoginServer {
            cfg: cfg.clone(),
            tx: None,
            can_account_update: false,
            status_timer: None,
            dead: false,
        }
    }
}

impl World {
    pub fn ls_send(&self, idx: usize, op: u16, data: &[u8]) {
        if let Some(tx) = self.ls.get(idx).and_then(|l| l.tx.as_ref()) {
            let _ = tx.send(eq_servertalk::message(op, data));
        }
    }

    pub fn ls_send_all(&self, op: u16, data: &[u8]) {
        for i in 0..self.ls.len() {
            self.ls_send(i, op, data);
        }
    }

    pub fn ls_connected_any(&self) -> bool {
        self.ls.iter().any(|l| l.tx.is_some())
    }

    /// LoginServer::SendInfo: ServerOP_NewLSInfo
    fn ls_send_info(&mut self, idx: usize, local_ip: &str) {
        let mut l: LoginserverNewWorldRequest = zeroed();
        set_cstr(&mut l.protocol_version, PROTOCOL_VERSION.as_bytes());
        set_cstr(&mut l.server_version, LOGIN_VERSION.as_bytes());
        set_cstr(
            &mut l.server_long_name,
            &crate::text::bytes(&self.cfg.long_name),
        );
        set_cstr(
            &mut l.server_short_name,
            &crate::text::bytes(&self.cfg.short_name),
        );
        let ls = &self.ls[idx].cfg;
        // strn0cpy(.., 30)
        set_cstr(&mut l.account_name[..30], ls.account.as_bytes());
        set_cstr(&mut l.account_password[..30], ls.password.as_bytes());
        if !self.cfg.world_address.is_empty() {
            set_cstr(&mut l.remote_ip_address, self.cfg.world_address.as_bytes());
        }
        if !self.cfg.local_address.is_empty() {
            set_cstr(&mut l.local_ip_address, self.cfg.local_address.as_bytes());
        } else {
            set_cstr(&mut l.local_ip_address, local_ip.as_bytes());
            self.cfg.local_address = local_ip.to_string();
        }
        eq_log::info!(
            "[login] protocol_version [{}] server_version [{}] long_name [{}] short_name [{}] account_name [{}] remote_ip_address [{}] local_ip [{}]",
            PROTOCOL_VERSION,
            LOGIN_VERSION,
            self.cfg.long_name,
            self.cfg.short_name,
            ls.account,
            self.cfg.world_address,
            self.cfg.local_address
        );
        self.ls_send(idx, ops::NewLSInfo, &to_vec(&l));
    }

    /// LoginServer::SendStatus
    pub fn ls_send_status(&self, idx: usize) {
        let mut s: LoginserverWorldStatusUpdate = zeroed();
        s.status = if self.cfg.locked || self.numzones == 0 {
            -2
        } else {
            self.numplayers as i32
        };
        s.num_zones = self.numzones as i32;
        s.num_players = self.numplayers as i32;
        self.ls_send(idx, ops::LSStatus, &to_vec(&s));
    }

    pub fn ls_send_status_all(&self) {
        for i in 0..self.ls.len() {
            self.ls_send_status(i);
        }
    }

    /// LoginServer::Connect's OnConnect (the connection itself is the loginserver task): SendInfo,
    /// SendStatus, SendLSZones, and the 15 s status timer
    pub fn ls_connected(&mut self, idx: usize, tx: UnboundedSender<Vec<u8>>, local_ip: String) {
        let Some(l) = self.ls.get_mut(idx) else {
            return;
        };
        if l.dead {
            return;
        }
        eq_log::info!(
            "[login] Connected to Loginserver [{}:{}]",
            l.cfg.host,
            l.cfg.port
        );
        l.tx = Some(tx);
        l.status_timer = Some(Timer::new(15000));
        self.ls_send_info(idx, &local_ip);
        self.ls_send_status(idx);
        self.zones_send_ls_zones();
    }

    pub fn ls_down(&mut self, idx: usize) {
        if let Some(l) = self.ls.get_mut(idx) {
            l.tx = None;
        }
    }

    /// the status timers (EQ::Timer, 15 s, repeating)
    pub fn ls_process(&mut self) {
        let due: Vec<usize> = self
            .ls
            .iter_mut()
            .enumerate()
            .filter_map(|(i, l)| l.status_timer.as_mut()?.check().then_some(i))
            .collect();
        for i in due {
            self.ls_send_status(i);
        }
    }

    /// LoginServerList::SendAccountUpdate (ServerOP_LSAccountUpdate from a zone)
    pub fn ls_send_account_update(&mut self, p: &[u8]) {
        eq_log::info!(
            "[login] Requested to send ServerOP_LSAccountUpdate packet to all loginservers"
        );
        for i in 0..self.ls.len() {
            if !self.ls[i].can_account_update || self.ls[i].tx.is_none() {
                continue;
            }
            let mut req: LoginserverAccountUpdate = read_padded(p);
            let l = &self.ls[i].cfg;
            eq_log::info!(
                "[login] Sending ServerOP_LSAccountUpdate packet to loginserver: [{}]:[{}]",
                l.host,
                l.port
            );
            set_cstr(&mut req.world_account[..30], l.account.as_bytes());
            set_cstr(&mut req.world_password[..30], l.password.as_bytes());
            // the C++ sends the zone's packet (its own size) with these fields rewritten
            let mut out = p.to_vec();
            let b = to_vec(&req);
            let n = out.len().min(b.len());
            out[..n].copy_from_slice(&b[..n]);
            self.ls_send(i, ops::LSAccountUpdate, &out);
        }
    }

    /// UsertoWorldReq(Leg): may this LS account enter? (locked, full, suspended, banned, online)
    async fn ls_user_to_world(&mut self, idx: usize, legacy: bool, p: &[u8]) {
        let (lsaccountid, worldid, from_id, login) = if legacy {
            let Some(r) = read::<UsertoWorldRequestLegacy>(p) else {
                return;
            };
            (r.lsaccountid, r.worldid, r.FromID, b"eqemu".to_vec())
        } else {
            let Some(r) = read::<UsertoWorldRequest>(p) else {
                return;
            };
            (r.lsaccountid, r.worldid, r.FromID, cstr(&r.login))
        };
        // Guard: an account that cannot be read may be a banned one: it waits, the database is asked
        // again at the next try
        let read = match self.db.account_from_lsid_checked(&login, lsaccountid).await {
            Some(a) => self.db.account_status(a.map_or(0, |a| a.0)).await,
            None => None,
        };
        let status = read.unwrap_or(0);
        let min_bypass = self.rules.i("GM:MinStatusToBypassLockedServer");
        let max = self.cfg.max_clients;
        let response = if read.is_none() || self.cfg.locked && (status as i32) < min_bypass {
            STATUS_WORLD_UNAVAIL
        } else if self.numplayers as i32 >= max
            && max != -1
            && max != 255
            && (status as i32) < min_bypass
        {
            STATUS_AT_CAPACITY
        } else if status == -1 {
            STATUS_SUSPENDED
        } else if status == -2 {
            STATUS_BANNED
        } else if self.rules.b("World:EnforceCharacterLimitAtLogin")
            && self.is_account_in_game(lsaccountid)
        {
            STATUS_ALREADY_ONLINE
        } else {
            STATUS_SUCCESS
        };
        if legacy {
            let mut r: UsertoWorldResponseLegacy = zeroed();
            r.lsaccountid = lsaccountid;
            r.ToID = from_id;
            r.worldid = worldid;
            r.response = response;
            self.ls_send(idx, ops::UsertoWorldRespLeg, &to_vec(&r));
        } else {
            let mut r: UsertoWorldResponse = zeroed();
            r.lsaccountid = lsaccountid;
            r.ToID = from_id;
            set_cstr(&mut r.login, &login);
            r.worldid = worldid;
            r.response = response;
            self.ls_send(idx, ops::UsertoWorldResp, &to_vec(&r));
        }
    }

    pub async fn ls_message(&mut self, idx: usize, op: u16, p: &[u8]) {
        match op {
            ops::UsertoWorldReqLeg => self.ls_user_to_world(idx, true, p).await,
            ops::UsertoWorldReq => self.ls_user_to_world(idx, false, p).await,
            ops::LSClientAuthLeg => {
                // cereal binary archive of the packed fields (130 bytes)
                if p.len() < 4 + 30 + 30 + 1 + 2 + 4 + 1 {
                    eq_log::error!("[login] Error parsing ClientAuthLegacy packet from world");
                    return;
                }
                let u32at = |i: usize| u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]);
                let admin = i16::from_le_bytes([p[65], p[66]]);
                self.cle_add(
                    u32at(0),
                    b"eqemu",
                    cstr_at(&p[4..34]),
                    cstr_at(&p[34..64]),
                    admin,
                    u32at(67),
                    p[71],
                )
                .await;
            }
            ops::LSClientAuth => {
                if p.len() < size::<ClientAuth>() {
                    eq_log::error!("[login] Error parsing ClientAuth packet from world");
                    return;
                }
                let Some(r) = read::<ClientAuth>(p) else {
                    return;
                };
                eq_log::info!(
                    "[login] Processing Loginserver Auth | account_id [{}] account_name [{}] loginserver_name [{}]",
                    { r.loginserver_account_id },
                    lossy(&cstr(&r.account_name)),
                    lossy(&cstr(&r.loginserver_name))
                );
                self.cle_add(
                    r.loginserver_account_id,
                    &cstr(&r.loginserver_name),
                    &cstr(&r.account_name),
                    &cstr(&r.key),
                    r.is_world_admin,
                    r.ip_address,
                    r.is_client_from_local_network,
                )
                .await;
            }
            ops::LSFatalError => {
                let err = if p.len() > 1 {
                    lossy(cstr_at(p))
                } else {
                    String::new()
                };
                let l = &mut self.ls[idx];
                let mut reason = String::new();
                if err.contains("Worldserver Account / Password INVALID") {
                    reason = "Usually this indicates you do not have a valid [account] and [password] (worldserver) account associated with your loginserver configuration. ".into();
                }
                eq_log::error!(
                    "[login] Login server [{}:{}] responded with fatal error [{}] {}",
                    l.cfg.host,
                    l.cfg.port,
                    err,
                    reason
                );
                // m_client.release(): the link is abandoned (leaked, still connected, unused)
                l.dead = true;
                l.tx = None;
                l.status_timer = None;
            }
            ops::SystemwideMessage => {
                if p.len() < size::<ServerSystemwideMessage>() {
                    return;
                }
                let s: ServerSystemwideMessage = read_padded(p);
                let msg = cstr_at(&p[size::<ServerSystemwideMessage>()..]).to_vec();
                self.send_emote_raw(b"", 0, 0, s.r#type, &msg);
            }
            ops::LSRemoteAddr => {
                if self.cfg.world_address.is_empty() {
                    self.cfg.world_address = lossy(cstr_at(p));
                    eq_log::info!(
                        "[login] Loginserver provided [{}] as world address",
                        self.cfg.world_address
                    );
                }
            }
            ops::LSAccountUpdate => {
                eq_log::info!("[login] Received ServerOP_LSAccountUpdate packet from loginserver");
                self.ls[idx].can_account_update = true;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pod::size;

    #[test]
    fn login_struct_sizes() {
        // the loginserver port parses these sizes (crates/loginserver/src/world.rs)
        assert_eq!(size::<LoginserverNewWorldRequest>(), 653);
        assert_eq!(size::<UsertoWorldRequest>(), 144);
        assert_eq!(size::<UsertoWorldResponse>(), 81);
        assert_eq!(size::<ClientAuth>(), 136);
        assert_eq!(size::<LoginserverWorldStatusUpdate>(), 12);
        assert_eq!(size::<LoginserverAccountUpdate>(), 249);
        let _ = (STATUS_SUSPENDED, STATUS_BANNED);
    }
}
