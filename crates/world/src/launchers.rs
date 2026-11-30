//! LauncherList / LauncherLink / EQLConfig (world/launcher_list.cpp, launcher_link.cpp,
//! eql_config.cpp): eqlaunch processes and the zones world asks them to start.

use std::collections::BTreeMap;

use crate::ops;
use crate::pod::{cstr, read_padded, set_cstr, to_vec, zeroed};
use crate::structs::emu::{LauncherConnectInfo, LauncherZoneRequest, LauncherZoneStatus};
use crate::text::lossy;
use crate::timer::Timer;
use crate::world::{ConnId, World};

const ZR_START: u8 = 0;
const ZR_RESTART: u8 = 1;
const ZR_STOP: u8 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoneState {
    pub port: u16,
    pub up: bool,
    pub starts: u32,
}

#[derive(Clone, Debug, Default)]
pub struct EqlConfig {
    pub dynamics: i32,
    pub zones: BTreeMap<String, u16>,
}

#[derive(Debug)]
pub struct Link {
    pub id: i32,
    pub conn: ConnId,
    pub name: String,
    pub states: BTreeMap<String, ZoneState>,
    pub dynamic_count: u8,
    pub boot_timer: Timer,
}

#[derive(Debug, Default)]
pub struct Launchers {
    pub next_id: i32,
    pub pending: Vec<Link>,
    pub active: BTreeMap<String, Link>,
    pub configs: BTreeMap<String, EqlConfig>,
}

fn zone_request(cmd: u8, short_name: &str, port: u16) -> Vec<u8> {
    let mut r: LauncherZoneRequest = zeroed();
    // strn0cpy(s->short_name, short_name, 32)
    set_cstr(&mut r.short_name[..32], short_name.as_bytes());
    r.command = cmd;
    r.port = port;
    to_vec(&r)
}

impl Launchers {
    pub fn add(&mut self, conn: ConnId) {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        eq_log::info!("[launcher] Adding pending launcher [{id}]");
        self.pending.push(Link {
            id,
            conn,
            name: String::new(),
            states: BTreeMap::new(),
            dynamic_count: 0,
            boot_timer: Timer::disabled(2000),
        });
    }

    pub fn remove(&mut self, conn: ConnId) {
        if let Some(i) = self.pending.iter().position(|l| l.conn == conn) {
            self.pending.remove(i);
        }
        if let Some(k) = self
            .active
            .iter()
            .find(|(_, l)| l.conn == conn)
            .map(|(k, _)| k.clone())
        {
            self.active.remove(&k);
        }
    }

    fn link_mut(&mut self, conn: ConnId) -> Option<&mut Link> {
        self.pending
            .iter_mut()
            .chain(self.active.values_mut())
            .find(|l| l.conn == conn)
    }
}

impl World {
    /// LauncherList::LoadList + EQLConfig::LoadSettings
    pub async fn launchers_load(&mut self) {
        let names = self.db.launcher_names().await;
        for n in names {
            let cfg = self.db.launcher_config(&n).await;
            self.launchers.configs.insert(n, cfg);
        }
    }

    fn launcher_start_zone(&self, conn: ConnId, name: &str, port: u16) {
        self.conn_send(
            conn,
            ops::LauncherZoneRequest,
            &zone_request(ZR_START, name, port),
        );
    }

    pub fn launcher_restart_zone(&self, conn: ConnId, name: &str) {
        self.conn_send(
            conn,
            ops::LauncherZoneRequest,
            &zone_request(ZR_RESTART, name, 0),
        );
    }

    fn launcher_stop_zone(&self, conn: ConnId, name: &str) {
        self.conn_send(
            conn,
            ops::LauncherZoneRequest,
            &zone_request(ZR_STOP, name, 0),
        );
    }

    /// LauncherLink::BootDynamics
    fn launcher_boot_dynamics(&mut self, conn: ConnId, new_count: u8) {
        let Some(l) = self.launchers.link_mut(conn) else {
            return;
        };
        if l.dynamic_count == new_count {
            return;
        }
        let mut start = vec![];
        let mut stop = vec![];
        if l.dynamic_count < new_count {
            for _ in l.dynamic_count..new_count {
                let mut index = l.dynamic_count.wrapping_add(1);
                while index < 255 {
                    let n = format!("dynamic_{index:02}");
                    if !l.states.contains_key(&n) {
                        l.states.insert(n.clone(), ZoneState::default());
                        start.push(n);
                        break;
                    }
                    index += 1;
                }
            }
            l.dynamic_count = new_count;
        } else if new_count == 0 {
            // every zone, static ones too; m_dynamicCount is left as it was (kept C++ bug)
            stop.extend(l.states.keys().cloned());
        } else {
            let mut found = 0;
            for k in l.states.keys() {
                if k.starts_with("dynamic_") {
                    if found >= new_count {
                        stop.push(k.clone());
                    } else {
                        found += 1;
                    }
                }
            }
            l.dynamic_count = new_count;
        }
        for n in start {
            self.launcher_start_zone(conn, &n, 0);
        }
        for n in stop {
            self.launcher_stop_zone(conn, &n);
        }
    }

    pub async fn launcher_message(&mut self, conn: ConnId, op: u16, p: &[u8]) {
        match op {
            0 | ops::KeepAlive => {}
            ops::ZAAuth => {
                let name = self
                    .launchers
                    .link_mut(conn)
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                eq_log::info!(
                    "[launcher] Got authentication from [{name}] when they are already authenticated"
                );
            }
            ops::LauncherConnectInfo => {
                let it: LauncherConnectInfo = read_padded(p);
                let name = lossy(&cstr(&it.name));
                let Some(l) = self.launchers.link_mut(conn) else {
                    return;
                };
                if !l.name.is_empty() {
                    eq_log::info!(
                        "[launcher] Launcher [{}] received an additional connect packet with name [{}]. Ignoring",
                        l.name,
                        name
                    );
                    return;
                }
                l.name = name.clone();
                let Some(cfg) = self.launchers.configs.get(&name).cloned() else {
                    eq_log::info!("[launcher] Unknown launcher [{name}] connected. Disconnecting");
                    self.conn_disconnect(conn);
                    return;
                };
                eq_log::info!(
                    "[launcher] Launcher Identified itself as [{name}]. Loading zone list"
                );
                let Some(l) = self.launchers.link_mut(conn) else {
                    return;
                };
                for (z, port) in &cfg.zones {
                    eq_log::info!("[launcher] [{name}] Loaded zone [{z}] on port [{port}]");
                    l.states.insert(
                        z.clone(),
                        ZoneState {
                            port: *port,
                            up: false,
                            starts: 0,
                        },
                    );
                }
                self.launcher_boot_dynamics(conn, cfg.dynamics as u8);
                if let Some(l) = self.launchers.link_mut(conn) {
                    l.boot_timer.restart();
                }
            }
            ops::LauncherZoneStatus => {
                let it: LauncherZoneStatus = read_padded(p);
                let zname = lossy(&cstr(&it.short_name));
                let Some(l) = self.launchers.link_mut(conn) else {
                    return;
                };
                let Some(st) = l.states.get_mut(&zname) else {
                    eq_log::info!(
                        "[launcher] [{}] reported state for zone [{}] which it does not have",
                        l.name,
                        zname
                    );
                    return;
                };
                eq_log::info!(
                    "[launcher] [{}] [{}] reported state [{}] ([{}] starts)",
                    l.name,
                    zname,
                    if it.running != 0 {
                        "STARTED"
                    } else {
                        "STOPPED"
                    },
                    { it.start_count }
                );
                st.up = it.running != 0;
                st.starts = it.start_count;
            }
            _ => eq_log::info!(
                "[launcher] Unknown ServerOPcode from launcher {op:#06x}, size [{}]",
                p.len()
            ),
        }
    }

    /// LauncherList::Process (+ each link's 100 ms boot timer)
    pub fn launchers_process(&mut self) {
        let mut i = 0;
        while i < self.launchers.pending.len() {
            if self.launchers.pending[i].name.is_empty() {
                i += 1;
                continue;
            }
            let l = self.launchers.pending.remove(i);
            if self.launchers.active.contains_key(&l.name) {
                // the C++ deletes the old LauncherLink while its connection stays open (its
                // callbacks then point at freed memory); here the old link is just forgotten
                eq_log::info!("[launcher] Ghosting launcher [{}]", l.name);
            }
            eq_log::info!(
                "[launcher] Removing pending launcher [{}]. Adding [{}] to active list",
                l.id,
                l.name
            );
            self.launchers.active.insert(l.name.clone(), l);
        }
        let mut boots = vec![];
        for l in self
            .launchers
            .pending
            .iter_mut()
            .chain(self.launchers.active.values_mut())
        {
            if l.boot_timer.check_no_reset() {
                for (n, s) in &l.states {
                    if !s.up {
                        boots.push((l.conn, n.clone(), s.port));
                    }
                }
                l.boot_timer.disable();
            }
        }
        for (c, n, port) in boots {
            self.launcher_start_zone(c, &n, port);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_request_layout() {
        // LauncherZoneRequest: command u8, short_name[33], port u16 (36 bytes, pack 1)
        let b = zone_request(ZR_START, "dynamic_01", 7001);
        assert_eq!(b.len(), 36);
        assert_eq!(b[0], 0);
        assert_eq!(&b[1..11], b"dynamic_01");
        assert_eq!(&b[34..36], &7001u16.to_le_bytes());
        let long = "x".repeat(40);
        let b = zone_request(ZR_STOP, &long, 0);
        assert_eq!(b[0], 2);
        assert_eq!(&b[1..32], "x".repeat(31).as_bytes());
        assert_eq!(b[32], 0);
    }
}
