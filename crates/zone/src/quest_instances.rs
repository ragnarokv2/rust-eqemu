//! The database half of the instance functions a script calls (`eq.create_instance` ...).
//!
//! The quest engine runs on its own thread and a script uses the answer in the next line, so the
//! calls block that thread on a runtime and a database pool of its own (the zone's runtime is
//! blocked waiting for the event to finish).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use eq_quest_lua::{DzInfo, ExpCall, ExpReply, HostAction, InstanceCall};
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
    rt: RefCell<Option<(Rc<tokio::runtime::Runtime>, Db)>>,
    /// default, content
    shared: RefCell<[Option<Rc<crate::quest_sql::Session>>; 2]>,
}

impl InstanceBackend {
    pub fn new(slot: InstanceSlot) -> Self {
        Self {
            slot,
            rt: RefCell::new(None),
            shared: Default::default(),
        }
    }

    /// A database write on the script thread; `None`: no backend yet.
    pub(crate) fn write<T>(&self, f: impl AsyncFnOnce(Db) -> T) -> Option<T> {
        self.on_rt(|r, db, _| r.block_on(f(db.clone())))
    }

    /// Runs `f` with this thread's runtime and its own pool, made on the first call. `None`: the zone has
    /// not filled the slot yet, or the runtime could not be built.
    fn on_rt<T>(
        &self,
        f: impl FnOnce(&Rc<tokio::runtime::Runtime>, &Db, &InstanceCfg) -> T,
    ) -> Option<T> {
        let guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = guard.as_ref()?;
        let mut rt = self.rt.borrow_mut();
        if rt.is_none() {
            let r = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()?;
            let db = r.block_on(async { cfg.db.detached() });
            *rt = Some((Rc::new(r), db));
        }
        let (r, db) = rt.as_ref()?;
        Some(f(r, db, cfg))
    }

    /// The expedition calls (create validates and writes at once); the zone follows up with the actions.
    /// `party`: for a create, the requester's group or raid as the zone holds it.
    pub fn expedition(
        &self,
        c: ExpCall,
        party: Option<crate::dz_db::Party>,
    ) -> (ExpReply, Vec<HostAction>) {
        self.on_rt(|r, db, cfg| r.block_on(run_expedition(db, cfg, c, party)))
            .unwrap_or_default()
    }

    /// The getters `GetLearnableDisciplines` / `GetScribeableSpells` of the scripts: the ids a character may
    /// learn once `Spells:EnableSpellGlobals` / `EnableSpellBuckets` have had their say (nothing to ask with
    /// both off).
    pub fn filter_learnable(&self, ids: Vec<u16>, character_id: u32) -> Vec<u16> {
        let guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        let Some(cfg) = guard.as_ref() else {
            return ids;
        };
        let (globals, buckets) = (
            cfg.rules.b("Spells:EnableSpellGlobals"),
            cfg.rules.b("Spells:EnableSpellBuckets"),
        );
        if !globals && !buckets {
            return ids;
        }
        let mut rt = self.rt.borrow_mut();
        if rt.is_none() {
            let Ok(r) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return ids;
            };
            let db = r.block_on(async { cfg.db.detached() });
            *rt = Some((Rc::new(r), db));
        }
        let Some((r, db)) = rt.as_ref() else {
            return ids;
        };
        r.block_on(async {
            let mut out = Vec::with_capacity(ids.len());
            for sid in ids {
                if crate::spell_gates::learnable(db, globals, buckets, sid, character_id).await {
                    out.push(sid);
                }
            }
            out
        })
    }

    /// Whether `Spells:EnableSpellGlobals` or `EnableSpellBuckets` is on.
    pub fn learn_gates_active(&self) -> bool {
        let guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().is_some_and(|cfg| {
            cfg.rules.b("Spells:EnableSpellGlobals") || cfg.rules.b("Spells:EnableSpellBuckets")
        })
    }

    /// The data bucket and quest global calls of the scripts.
    pub fn data(&self, c: eq_quest_lua::DataCall) -> Option<String> {
        self.on_rt(|r, db, _| r.block_on(crate::data_bucket::run(db, c)))
            .flatten()
    }

    /// `BotDatabase::GetBot*ByID` for a script: the `bot_data` row.
    pub fn bot_row(&self, bot_id: u32) -> Option<eq_quest_lua::BotRow> {
        self.on_rt(|r, db, _| {
            r.block_on(async {
                crate::bot::db::find_bot(db, bot_id)
                    .await
                    .map(|e| eq_quest_lua::BotRow {
                        class: e.class_ as u8,
                        gender: e.gender as u8,
                        level: e.level,
                        name: e.name,
                        race: e.race as u16,
                    })
            })
        })
        .flatten()
    }

    /// `BotDatabase::GetBotIDsByCharacterID` for a script.
    pub fn bot_ids(&self, character_id: u32, class_id: u8) -> Vec<u32> {
        self.on_rt(|r, db, _| {
            r.block_on(crate::bot::db::get_bot_ids_by_character_id(
                db,
                character_id,
                class_id,
            ))
        })
        .unwrap_or_default()
    }

    /// The connection of a script's `Database`: a new one with `own`, else the one all plain
    /// `Database()` objects of this thread share (one for the content database).
    pub fn sql_open(
        &self,
        conn: eq_quest_lua::SqlConn,
        own: bool,
    ) -> Result<Rc<crate::quest_sql::Session>, String> {
        let failed = || "Failed to connect to db type [0]".to_string();
        let (rt, db) = self
            .on_rt(|r, db, _| (r.clone(), db.clone()))
            .ok_or_else(failed)?;
        if own {
            return crate::quest_sql::Session::own(rt, db, conn);
        }
        let mut shared = self.shared.borrow_mut();
        let slot = &mut shared[usize::from(conn == eq_quest_lua::SqlConn::Content)];
        Ok(slot
            .get_or_insert_with(|| crate::quest_sql::Session::shared(rt, db, conn))
            .clone())
    }

    /// After each request to the script thread: a transaction a script left open on a shared
    /// connection is rolled back, so it holds no row lock the zone would wait for.
    pub fn sql_end_event(&self) {
        for s in self.shared.borrow().iter().flatten() {
            s.end_event();
        }
        crate::quest_sql::handler_done();
    }

    /// `SharedDatabase::GetItem` for an item the zone has not read yet: the C++ maps every item,
    /// the zone reads them as they are needed (`DbItems`), and a script asks for one in the
    /// middle of an event (`eq.item_link`, an item field) where the zone cannot read it.
    pub fn item(&self, item_id: u32) -> Option<crate::item_data::ItemData> {
        if item_id == 0 {
            return None;
        }
        self.on_rt(|r, db, cfg| {
            let rows = r
                .block_on(crate::item_data::item_rows(db, vec![item_id]))
                .ok()?;
            let lr = crate::item_data::LoadRules::from(&cfg.rules);
            rows.first()
                .map(|row| crate::item_data::fill_item(row, &lr))
        })
        .flatten()
    }

    pub fn call(&self, c: InstanceCall) -> u32 {
        self.on_rt(|r, db, cfg| r.block_on(run(db, cfg, c)))
            .unwrap_or(0)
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

pub(crate) fn dz_info(d: &crate::dz_db::Dz) -> DzInfo {
    let now = crate::instances::unix_now() as i64;
    DzInfo {
        name: d.name.clone(),
        leader: d.leader.name.clone(),
        zone_id: d.zone_id,
        instance_id: d.instance_id,
        version: d.version,
        min_players: d.min_players,
        max_players: d.max_players,
        seconds_remaining: d.seconds_remaining(now),
        locked: d.locked,
        members: d.members.iter().map(|m| (m.name.clone(), m.id)).collect(),
        lockouts: d.lockouts.iter().map(|l| l.event.clone()).collect(),
        uuid: d.uuid.clone(),
        lockout_secs: d
            .lockouts
            .iter()
            .map(|l| (l.event.clone(), (l.expire_time - now).max(0) as u32))
            .collect(),
    }
}

/// DynamicZone::TryCreate for an expedition: the request checks, then the rows, the members and
/// the lockouts the request carries
#[allow(clippy::too_many_arguments)]
async fn create_expedition(
    db: &Db,
    cfg: &InstanceCfg,
    mut dz: crate::dz_db::Dz,
    character_id: u32,
    character_name: &str,
    disable_messages: bool,
    party: crate::dz_db::Party,
) -> (ExpReply, Vec<HostAction>) {
    use crate::dz_db::{DzMember, RequestMessage, status, str_id};
    use crate::worldserver::chat::{RED, WHITE};
    let now = crate::instances::unix_now() as i64;
    // the zone's answer, not the script's GM flag: that one says nothing about the status
    let bypass = party.gm_bypass;
    let req = db
        .dz_request(&dz, character_id, character_name, bypass, now, party)
        .await;
    let mut actions = vec![];
    // IsPlayerCountValidated runs only when nothing else refused the request, and a bypass passes it
    if bypass && req.allowed {
        actions.push(HostAction::DzMessages {
            character_id,
            messages: vec![(
                WHITE,
                0,
                vec!["Your GM Status allows you to bypass expedition minimum and maximum player restrictions.".into()],
            )],
        });
    }
    // `disable_messages` (ExpeditionRequest::m_silent): the leader hears none of the request's checks;
    // DZ_PREVENT_ENTERING and DZ_AVAILABLE (DynamicZone::TryCreate) are sent anyway
    let mut msgs: Vec<(u32, u32, Vec<String>)> = req
        .messages
        .iter()
        .filter(|_| !disable_messages)
        .map(|m| match m {
            RequestMessage::Str(id, a) => (RED, *id, a.clone()),
            RequestMessage::Text(t) => (RED, 0, vec![t.clone()]),
        })
        .collect();
    if !req.allowed {
        actions.push(HostAction::DzMessages {
            character_id: req.leader_id,
            messages: msgs,
        });
        return (ExpReply::default(), actions);
    }
    dz.leader = DzMember {
        id: req.leader_id,
        name: req.leader_name.clone(),
        status: status::ONLINE,
    };
    let id = db.dz_create(&mut dz, &cfg.rules).await;
    if id == 0 {
        msgs.push((RED, str_id::DZ_PREVENT_ENTERING, vec![]));
        actions.push(HostAction::DzMessages {
            character_id: req.leader_id,
            messages: msgs,
        });
        return (ExpReply::default(), actions);
    }
    for m in &req.members {
        db.dz_add_member(&dz, m.id).await;
    }
    let lockouts: Vec<_> = req
        .lockouts
        .iter()
        .map(|l| crate::dz_db::DzLockout {
            expedition: dz.name.clone(),
            ..l.clone()
        })
        .collect();
    db.dz_save_lockouts(id, &lockouts).await;
    msgs.push((
        crate::dz::SYSTEM,
        str_id::DZ_AVAILABLE,
        vec![dz.name.clone()],
    ));
    if req.members.len() < req.requested {
        // DzNotAllAdded (common/dynamic_zone_base.h)
        let group = if req.is_raid { "raid" } else { "group" };
        msgs.push((
            crate::dz::SYSTEM,
            0,
            vec![format!(
                "Not all players in your {group} were added to the expedition. The expedition can take a \
                 maximum of {} players, and your {group} has {}.",
                dz.max_players, req.requested
            )],
        ));
    }
    actions.push(HostAction::DzMessages {
        character_id: req.leader_id,
        messages: msgs,
    });
    actions.push(HostAction::DzCreated { dz_id: id });
    (ExpReply { id, info: None }, actions)
}

pub(crate) async fn run_expedition(
    db: &Db,
    cfg: &InstanceCfg,
    c: ExpCall,
    party: Option<crate::dz_db::Party>,
) -> (ExpReply, Vec<HostAction>) {
    use crate::dz_db::{DZ_TYPE_EXPEDITION, Dz};
    let none = (ExpReply::default(), vec![]);
    match c {
        ExpCall::Create {
            requester: _,
            character_id,
            character_name,
            gm: _,
            zone,
            version,
            duration,
            name,
            min_players,
            max_players,
            disable_messages,
        } => {
            let zone_id = zone
                .parse::<u32>()
                .ok()
                .or_else(|| cfg.zones.get(&zone.to_lowercase()).copied())
                .unwrap_or(0);
            if zone_id == 0 || character_id == 0 {
                return none;
            }
            // the zone could not be asked for the group: never go ahead as the requester alone
            let Some(party) = party else { return none };
            let dz = Dz {
                name,
                min_players,
                max_players,
                zone_id,
                version: version.max(0) as u32,
                duration,
                ..Dz::new_expedition()
            };
            create_expedition(
                db,
                cfg,
                dz,
                character_id,
                &character_name,
                disable_messages,
                party,
            )
            .await
        }
        ExpCall::CreateFromTemplate {
            character_id,
            character_name,
            template_id,
            ..
        } => {
            // Client::CreateExpeditionFromTemplate: Zone::dz_template_cache is the table, read here
            use eq_db_repos::tables::dynamic_zone_templates::DynamicZoneTemplates;
            let t: Option<DynamicZoneTemplates> = async {
                let mut c = db.conn().await.ok()?;
                db.repo::<DynamicZoneTemplates>()
                    .find_one(&mut c, template_id)
                    .await
                    .ok()
            }
            .await
            .filter(|t| t.id != 0);
            let Some(t) = t else { return none };
            if t.zone_id <= 0 || character_id == 0 {
                return none;
            }
            // DynamicZoneBase::LoadTemplate
            let loc = |zone_id: i32, x, y, z, heading| crate::dz_db::DzLoc {
                zone_id: zone_id.max(0) as u32,
                x,
                y,
                z,
                heading,
            };
            let dz = Dz {
                zone_id: t.zone_id as u32,
                version: t.zone_version.max(0) as u32,
                name: t.name,
                min_players: t.min_players.max(0) as u32,
                max_players: t.max_players.max(0) as u32,
                duration: t.duration_seconds.max(0) as u32,
                switch_id: t.dz_switch_id,
                compass: loc(
                    t.compass_zone_id,
                    t.compass_x,
                    t.compass_y,
                    t.compass_z,
                    0.0,
                ),
                safe_return: loc(
                    t.return_zone_id,
                    t.return_x,
                    t.return_y,
                    t.return_z,
                    t.return_h,
                ),
                has_zone_in: t.override_zone_in != 0,
                zone_in: loc(0, t.zone_in_x, t.zone_in_y, t.zone_in_z, t.zone_in_h),
                ..Dz::new_expedition()
            };
            let Some(party) = party else { return none };
            create_expedition(db, cfg, dz, character_id, &character_name, false, party).await
        }
        ExpCall::Info(id) => match db.dz_load(id).await {
            Some(d) => (
                ExpReply {
                    id,
                    info: Some(dz_info(&d)),
                },
                vec![],
            ),
            None => none,
        },
        ExpCall::Exists(id) => (
            ExpReply {
                // FindDynamicZoneByID(dz_id, DynamicZoneType::Expedition)
                id: u32::from(
                    db.dz_load(id)
                        .await
                        .is_some_and(|d| d.kind == DZ_TYPE_EXPEDITION),
                ) * id,
                info: None,
            },
            vec![],
        ),
        ExpCall::ByCharacter(cid) => {
            let id = db
                .dz_load_all()
                .await
                .into_iter()
                .find(|d| d.kind == DZ_TYPE_EXPEDITION && d.has_member(cid))
                .map_or(0, |d| d.id);
            (ExpReply { id, info: None }, vec![])
        }
        ExpCall::ByZoneInstance { zone, instance } => {
            let id = if instance == 0 {
                0
            } else {
                db.dz_load_all()
                    .await
                    .into_iter()
                    // FindExpeditionByZone
                    .find(|d| {
                        d.kind == DZ_TYPE_EXPEDITION
                            && d.zone_id == zone
                            && d.instance_id == instance
                    })
                    .map_or(0, |d| d.id)
            };
            (ExpReply { id, info: None }, vec![])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Expedition:HasLockout` and `GetLockouts` report an expired lockout with no time left. Before, a
    /// script did not see it and could add the event again.
    #[test]
    fn an_expired_lockout_is_still_the_expeditions() {
        let d = crate::dz_db::Dz {
            lockouts: vec![crate::dz_db::DzLockout {
                event: "Boss".into(),
                expire_time: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(d.has_lockout("Boss"));
        let info = dz_info(&d);
        assert_eq!(info.lockouts, ["Boss"]);
        assert_eq!(info.lockout_secs, [("Boss".to_string(), 0)]);
    }

    /// `eq.get_expedition_by_dz_id` and `get_expedition_by_zone_instance` find expeditions only. Before,
    /// they also gave a script the dynamic zone of a task.
    #[tokio::test]
    async fn expedition_lookups_skip_other_dynamic_zones() {
        let tables = [
            ("instance_list", ""),
            ("instance_list_player", ""),
            ("respawn_times", ""),
            ("spawn_condition_values", ""),
            ("dynamic_zones", "1 = 0"),
            ("dynamic_zone_members", "1 = 0"),
            ("dynamic_zone_lockouts", "1 = 0"),
            ("character_data", "1 = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let cfg = InstanceCfg {
                db,
                rules: Rules::default(),
                zones: HashMap::new(),
            };
            for (kind, found) in [(crate::dz_db::DZ_TYPE_EXPEDITION, true), (3, false)] {
                let mut dz = crate::dz_db::Dz {
                    kind,
                    name: "x".into(),
                    zone_id: 2,
                    duration: 3600,
                    ..Default::default()
                };
                let id = cfg.db.dz_create(&mut dz, &cfg.rules).await;
                assert!(id > 0 && dz.instance_id > 0);
                for call in [
                    ExpCall::Exists(id),
                    ExpCall::ByZoneInstance {
                        zone: 2,
                        instance: dz.instance_id,
                    },
                ] {
                    let (reply, _) = run_expedition(&cfg.db, &cfg, call, None).await;
                    assert_eq!(reply.id == id, found, "kind {kind}");
                }
            }
        })
        .await;
    }

    /// The zone could not be asked who is in the group: the request must not go ahead as the requester alone.
    #[tokio::test]
    async fn an_expedition_whose_party_is_unknown_is_not_made_for_the_requester_alone() {
        let cfg = InstanceCfg {
            db: crate::itest::dead_db(),
            rules: Rules::default(),
            zones: HashMap::new(),
        };
        let call = ExpCall::Create {
            requester: 1,
            character_id: 1,
            character_name: "Aa".into(),
            gm: false,
            zone: "2".into(),
            version: 0,
            duration: 60,
            name: "x".into(),
            min_players: 2,
            max_players: 6,
            disable_messages: false,
        };
        let (reply, actions) = run_expedition(&cfg.db, &cfg, call, None).await;
        assert!(reply.id == 0 && actions.is_empty(), "{actions:?}");
    }
}
