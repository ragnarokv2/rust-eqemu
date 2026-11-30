//! The database half of the instance functions a script calls (`eq.create_instance` ...).
//!
//! The quest engine runs on its own thread and a script uses the answer in the next line, so the
//! calls block that thread on a runtime and a database pool of its own (the zone's runtime is
//! blocked waiting for the event to finish).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use eq_quest_lua::InstanceCall;
use mysql_async::prelude::Queryable;

use crate::db::Db;
use crate::rules::Rules;

/// What the zone gives the engine thread to reach the database with.
pub struct InstanceCfg {
    pub db: Db,
    pub rules: Rules,
    /// zone short name (lower case) -> zone id
    pub zones: HashMap<String, u32>,
}

/// The shared slot the zone fills after the engine started.
pub type InstanceSlot = Arc<Mutex<Option<InstanceCfg>>>;

pub struct InstanceBackend {
    slot: InstanceSlot,
    rt: RefCell<Option<(tokio::runtime::Runtime, Db)>>,
}

impl InstanceBackend {
    pub fn new(slot: InstanceSlot) -> Self {
        Self {
            slot,
            rt: RefCell::new(None),
        }
    }

    pub fn call(&self, c: InstanceCall) -> u32 {
        let guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        let Some(cfg) = guard.as_ref() else {
            return 0;
        };
        let mut rt = self.rt.borrow_mut();
        if rt.is_none() {
            let Ok(r) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return 0;
            };
            let db = r.block_on(async { cfg.db.detached() });
            *rt = Some((r, db));
        }
        let (r, db) = rt.as_ref().unwrap();
        r.block_on(run(db, cfg, c))
    }
}

async fn one_u32(db: &Db, sql: String) -> u32 {
    let Ok(mut c) = db.conn().await else { return 0 };
    let r: Vec<u32> = c.query(sql).await.unwrap_or_default();
    r.first().copied().unwrap_or(0)
}

async fn run(db: &Db, cfg: &InstanceCfg, c: InstanceCall) -> u32 {
    let zone_id = |name: &str| cfg.zones.get(&name.to_lowercase()).copied().unwrap_or(0);
    match c {
        InstanceCall::Create {
            zone,
            version,
            duration,
        } => {
            let zid = zone_id(&zone);
            if zid == 0 {
                return 0;
            }
            let Some(id) = db.get_unused_instance_id(&cfg.rules).await else {
                return 0;
            };
            if db.create_instance(id, zid, version as u32, duration).await {
                u32::from(id)
            } else {
                0
            }
        }
        InstanceCall::Destroy(id) => {
            db.delete_instance(id as u16, &cfg.rules).await;
            0
        }
        InstanceCall::SetDuration { instance, duration } => {
            db.set_instance_duration(instance as u16, duration).await;
            0
        }
        InstanceCall::IdOf {
            zone,
            character,
            version,
        } => u32::from(
            db.get_instance_id(zone_id(&zone), character, version as i16)
                .await,
        ),
        InstanceCall::TimerSeconds(id) => db.get_time_remaining_instance(id as u16).await.0,
        InstanceCall::Version(id) => u32::from(db.get_instance_version(id as u16).await),
        InstanceCall::ZoneId(id) => db.get_instance_zone_id(id as u16).await,
        InstanceCall::Assign {
            instance,
            character,
        } => u32::from(db.add_client_to_instance(instance as u16, character).await),
        InstanceCall::AssignGroup {
            instance,
            character,
        } => {
            let g = one_u32(
                db,
                format!(
                    "SELECT group_id FROM {} WHERE character_id = {character} LIMIT 1",
                    db.t("group_id")
                ),
            )
            .await;
            if g != 0 {
                db.assign_group_to_instance(g, instance as u16).await;
            }
            0
        }
        InstanceCall::AssignRaid {
            instance,
            character,
        } => {
            let r = one_u32(
                db,
                format!(
                    "SELECT raidid FROM {} WHERE charid = {character} LIMIT 1",
                    db.t("raid_members")
                ),
            )
            .await;
            if r != 0 {
                db.assign_raid_to_instance(r, instance as u16).await;
            }
            0
        }
        InstanceCall::Remove {
            instance,
            character,
        } => u32::from(
            db.remove_client_from_instance(instance as u16, character)
                .await,
        ),
        InstanceCall::RemoveAll(id) => u32::from(db.remove_clients_from_instance(id as u16).await),
        InstanceCall::CheckByChar {
            instance,
            character,
        } => u32::from(
            db.check_instance_by_char_id(instance as u16, character)
                .await,
        ),
    }
}
