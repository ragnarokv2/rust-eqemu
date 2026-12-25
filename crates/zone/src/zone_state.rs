//! zone/zone_save_state.cpp: the live state of a zone's spawns (spawn points and their timers, NPC
//! position, hp, mana, endurance, loot, entity variables and buffs, dynamic NPCs, NPC corpses, the
//! zone variables) is written to `zone_state_spawns` when the zone shuts down and read back at the
//! next boot instead of a fresh populate. Everything is gated by `Zone:StateSavingOnShutdown`.
//!
//! The rows keep the C++ JSON shapes (cereal): the loot as `{copper, silver, gold, platinum,
//! entries: [{item_id, lootdrop_id, charges}]}`, the buffs as `{"buffs": [Buffs_Struct...]}`, the
//! variables as a flat string map.

use std::collections::BTreeMap;

use eq_db_repos::tables::character_buffs::CharacterBuffs;
use eq_db_repos::tables::lootdrop::Lootdrop;
use eq_db_repos::tables::lootdrop_entries::LootdropEntries;
use eq_db_repos::tables::spawn2::Spawn2 as Spawn2Row;
use eq_db_repos::tables::spawn2_disabled::Spawn2Disabled;
use eq_db_repos::tables::zone_state_spawns::ZoneStateSpawns;
use serde_json::{Value, json};

use crate::buffs::Buff;
use crate::death::Corpse;
use crate::loot::{Coin, LootItem};
use crate::npc::Npc;
use crate::spawn2::Spawn2;
use crate::timer::Timer;
use crate::{Server, log, unix_now};

/// A save's clear and insert in one transaction: a try that fails or is cut off leaves the rows there were
/// (`save_zone_state` removes them after the third). `before`: the newest row id from before the first try
/// that got to read it, so every row of the save is newer.
/// READ COMMITTED takes no gap locks: with them, zones saving at once (a host stop) deadlock each other.
pub(crate) async fn replace_zone_state(
    db: &crate::db::Db,
    zone_id: u32,
    instance_id: u32,
    rows: &[ZoneStateSpawns],
    before: &mut Option<i64>,
) -> Result<(), mysql_async::Error> {
    let mut c = db.conn().await?;
    let mut opts = mysql_async::TxOpts::default();
    opts.with_isolation_level(mysql_async::IsolationLevel::ReadCommitted);
    let mut tx = c.start_transaction(opts).await?;
    let repo = db.repo::<ZoneStateSpawns>();
    if before.is_none() {
        *before = Some(repo.get_max_id(&mut tx).await?);
    }
    repo.delete_where(
        &mut tx,
        &format!("`zone_id` = {zone_id} AND `instance_id` = {instance_id}"),
    )
    .await?;
    repo.insert_many(&mut tx, rows).await?;
    tx.commit().await
}

/// IsZoneStateValid: a state where every row is all zero or empty is not worth restoring.
pub fn is_zone_state_valid(spawns: &[ZoneStateSpawns]) -> bool {
    spawns.iter().any(|s| {
        !(s.hp == 0
            && s.mana == 0
            && s.endurance == 0
            && s.loot_data.is_empty()
            && s.entity_variables.is_empty()
            && s.buffs.is_empty())
    })
}

/// LootStateData as the C++ writes it (GetLootSerialized): the coin and (item, lootdrop, charges).
pub fn loot_serialized(coin: Coin, items: &[LootItem], with_charges: bool) -> String {
    let entries: Vec<Value> = items
        .iter()
        .map(|l| {
            json!({
                "item_id": l.item_id,
                "lootdrop_id": l.lootdrop_id,
                // the corpse version of the C++ leaves the charges out (they read back as 0)
                "charges": if with_charges { l.charges } else { 0 },
            })
        })
        .collect();
    json!({
        "copper": coin.copper, "silver": coin.silver, "gold": coin.gold, "platinum": coin.platinum,
        "entries": entries,
    })
    .to_string()
}

/// What LoadLootStateData reads back; None for invalid JSON or a missing field (cereal throws).
/// (item id, lootdrop id, charges)
pub type LootEntryState = (u32, u32, u16);

pub fn loot_parse(s: &str) -> Option<(Coin, Vec<LootEntryState>)> {
    let v: Value = serde_json::from_str(s).ok()?;
    let n = |v: &Value, k: &str| v.get(k)?.as_u64().map(|x| x as u32);
    let coin = Coin {
        copper: n(&v, "copper")?,
        silver: n(&v, "silver")?,
        gold: n(&v, "gold")?,
        platinum: n(&v, "platinum")?,
    };
    let mut entries = Vec::new();
    for e in v.get("entries")?.as_array()? {
        entries.push((
            n(e, "item_id")?,
            n(e, "lootdrop_id")?,
            n(e, "charges")? as u16,
        ));
    }
    Some((coin, entries))
}

/// GetVariablesDeserialized: a flat string map; invalid JSON gives an empty one.
pub fn vars_parse(s: &str) -> BTreeMap<String, String> {
    if s.is_empty() {
        return BTreeMap::new();
    }
    serde_json::from_str::<BTreeMap<String, String>>(s).unwrap_or_else(|_| {
        log!(ZoneState, "Invalid JSON data for entity variables");
        BTreeMap::new()
    })
}

fn buff_json(b: &Buff) -> Value {
    let r = &b.row;
    json!({
        "spellid": r.spell_id, "casterlevel": r.caster_level, "casterid": b.caster,
        "caster_name_str": r.caster_name, "ticsremaining": r.ticsremaining, "counters": r.counters,
        "hit_number": r.numhits, "melee_rune": r.melee_rune, "magic_rune": r.magic_rune,
        "dot_rune": r.dot_rune, "caston_x": r.caston_x, "caston_y": r.caston_y,
        "caston_z": r.caston_z, "ExtraDIChance": r.ExtraDIChance,
        // not kept by this zone's buff rows: the root break chance, the viral timer, the client flags
        "RootBreakChance": 0, "instrument_mod": r.instrument_mod, "virus_spread_time": 0,
        "persistant_buff": r.persistent != 0, "client": false, "UpdateClient": false,
    })
}

fn buff_from_json(v: &Value, slot: usize) -> Option<Buff> {
    let i = |k: &str| v.get(k)?.as_i64();
    Some(Buff {
        row: CharacterBuffs {
            slot_id: slot as u8,
            spell_id: i("spellid")? as u16,
            caster_level: i("casterlevel")? as u8,
            caster_name: v.get("caster_name_str")?.as_str()?.to_string(),
            ticsremaining: i("ticsremaining")? as i32,
            counters: i("counters")? as u32,
            numhits: i("hit_number")? as u32,
            melee_rune: i("melee_rune")? as u32,
            magic_rune: i("magic_rune")? as u32,
            persistent: u8::from(v.get("persistant_buff")?.as_bool()?),
            dot_rune: i("dot_rune")? as i32,
            caston_x: i("caston_x")? as i32,
            caston_y: i("caston_y")? as i32,
            caston_z: i("caston_z")? as i32,
            ExtraDIChance: i("ExtraDIChance")? as i32,
            instrument_mod: i("instrument_mod")? as i32,
            ..Default::default()
        },
        caster: i("casterid")? as u16,
    })
}

impl Server {
    fn state_where(&self, tail: &str) -> String {
        let (zid, inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        format!("zone_id = {zid} AND instance_id = {inst} AND {tail}")
    }

    /// The saved state could not be read: this boot runs without it and neither saves over it nor
    /// clears it, and the next one reads it again. (In a repop, which has cleared it, there is
    /// nothing to keep.)
    fn keep_zone_state(&mut self) {
        let (short, inst) = self.here();
        log!(
            Error,
            "Zone state of zone [{short}] instance [{inst}] could not be read: its rows are kept and \
             the zone runs without them"
        );
        if let Some(z) = self.zone.as_mut()
            && !z.spawns.save_state
        {
            z.spawns.state_kept = true;
        }
    }

    /// The zone variables at boot, tried three times.
    pub(crate) async fn boot_zone_variables(&mut self) {
        for attempt in 1..=3 {
            let unread = crate::db::unread(self.load_zone_variables_state()).await.1;
            // (no database at all, as in the host tests: there is nothing to read)
            if !unread || self.db.is_none() {
                return;
            }
            if attempt < 3 {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        }
        self.keep_zone_state();
    }

    /// Zone::ClearZoneState
    pub async fn clear_zone_state(&mut self, zone_id: u32, instance_id: u32) {
        self.delete_zone_state(zone_id, instance_id, "").await;
    }

    async fn delete_zone_state(&mut self, zone_id: u32, instance_id: u32, only: &str) {
        let db = self.db.clone();
        crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<ZoneStateSpawns>()
                    .delete_where(
                        &mut c,
                        &format!("`zone_id` = {zone_id} AND `instance_id` = {instance_id}{only}"),
                    )
                    .await
            }
            .await,
            "ClearZoneState",
        );
    }

    /// SaveNPCState: the NPC half of one state row.
    fn save_npc_state(&self, nid: u16, n: &Npc, s: &mut ZoneStateSpawns) {
        let vars: BTreeMap<&String, &String> = self
            .quest_prox
            .npc_vars
            .iter()
            .filter(|((id, _), _)| *id == nid)
            .map(|((_, k), v)| (k, v))
            .collect();
        if !vars.is_empty() {
            s.entity_variables = serde_json::to_string(&vars).unwrap_or_default();
        }
        let buffs: Vec<Value> = n
            .buffs
            .slots
            .iter()
            .flatten()
            .filter(|b| b.row.spell_id != 0 && b.row.spell_id != 65535)
            .map(buff_json)
            .collect();
        if !buffs.is_empty() {
            s.buffs = json!({ "buffs": buffs }).to_string();
        }
        s.npc_id = n.npc_type.npc_id;
        s.loot_data = loot_serialized(n.loot_coin, &n.loot_items, true);
        s.hp = n.current_hp;
        s.mana = n.mana;
        s.endurance = n.endurance;
        s.grid = n.wp.grid.max(0) as u32;
        s.current_waypoint = if n.wp.grid > 0 { n.wp.cur_wp } else { 0 };
        s.x = n.position[0];
        s.y = n.position[1];
        s.z = n.position[2];
        s.heading = n.position[3];
        s.created_at = unix_now();
    }

    /// Zone::SaveZoneState
    pub async fn save_zone_state(&mut self) {
        let Some(z) = self.zone.as_ref() else { return };
        let (zone_id, instance_id) = (z.zone_id, z.instance_id);
        let mut spawns: Vec<ZoneStateSpawns> = Vec::new();
        for sp in &z.spawns.spawn2_list {
            let mut s = ZoneStateSpawns {
                zone_id,
                instance_id,
                npc_id: sp.current_npc_id,
                spawn2_id: sp.spawn2_id,
                spawngroup_id: sp.spawngroup_id,
                x: sp.x,
                y: sp.y,
                z: sp.z,
                heading: sp.heading,
                respawn_time: sp.respawn_time,
                variance: sp.variance,
                grid: sp.grid,
                path_when_zone_idle: i16::from(sp.path_when_zone_idle),
                condition_id: sp.condition_id,
                condition_min_value: sp.condition_min_value,
                enabled: i16::from(sp.enabled),
                anim: u16::from(sp.anim),
                created_at: unix_now(),
                ..Default::default()
            };
            if let Some((nid, n)) = sp.npc.and_then(|id| Some((id, self.entity.npcs.get(&id)?))) {
                self.save_npc_state(nid, n, &mut s);
            }
            spawns.push(s);
        }
        // the NPCs that are not in the spawn2 list: quest and GM spawns
        for (&nid, n) in &self.entity.npcs {
            let ignore = n.spawn_group_id > 0
                || n.npc_type.npc_id < 100
                || n.npc_type.npc_id == 500 // Trap::CreateHiddenTrigger
                || n.aura.is_some()
                || n.swarm.is_some()
                || n.pet.is_some();
            if ignore {
                continue;
            }
            let mut s = ZoneStateSpawns {
                zone_id,
                instance_id,
                ..Default::default()
            };
            self.save_npc_state(nid, n, &mut s);
            spawns.push(s);
        }
        // the NPC corpses
        for c in self.entity.corpses.values().filter(|c| !c.is_player()) {
            spawns.push(ZoneStateSpawns {
                zone_id,
                instance_id,
                npc_id: c.loot.npc_type_id,
                is_corpse: 1,
                x: c.position[0],
                y: c.position[1],
                z: c.position[2],
                heading: c.position[3],
                created_at: unix_now(),
                loot_data: loot_serialized(c.loot.coin, &c.loot.items, false),
                decay_in_seconds: (c.decay.remaining() / 1000) as i32,
                ..Default::default()
            });
        }
        // the zone variables (GetZoneVariablesSerialized: one JSON object of name to value)
        if !self.quest_prox.zone_vars.is_empty() {
            spawns.push(ZoneStateSpawns {
                zone_id,
                instance_id,
                is_zone: 1,
                entity_variables: serde_json::to_string(&self.quest_prox.zone_vars)
                    .unwrap_or_default(),
                ..Default::default()
            });
        }
        if !is_zone_state_valid(&spawns) {
            log!(Info, "No valid zone state data to save");
            spawns.clear();
        }
        let n = spawns.len();
        let mut before = None;
        for attempt in 1..=3 {
            match replace_zone_state(&self.db, zone_id, instance_id, &spawns, &mut before).await {
                Ok(()) => {
                    log!(Info, "Saved [{n}] zone state spawns");
                    return;
                }
                Err(e) if attempt == 3 => {
                    crate::db::note_err(&e);
                    log!(
                        Error,
                        "Zone state of zone [{zone_id}] instance [{instance_id}] could not be saved, \
                         the previous one is removed: {e}"
                    );
                    // what stayed has been restored and looted since: kept, every later boot would
                    // hand the same loot out again. Not the rows of this save: a try whose reply was
                    // lost may have committed them. None: no try got far enough to commit.
                    let only = before.map_or_else(String::new, |id| format!(" AND `id` <= {id}"));
                    self.delete_zone_state(zone_id, instance_id, &only).await;
                }
                // jitter: two that deadlocked must not meet again
                Err(_) => {
                    let pause = 200 + ::rand::random::<u64>() % 200;
                    tokio::time::sleep(std::time::Duration::from_millis(pause)).await;
                }
            }
        }
    }

    /// Zone::LoadZoneVariablesState
    pub async fn load_zone_variables_state(&mut self) -> bool {
        let (zid, inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let _ = (zid, inst);
        let filter = self.state_where("is_zone = 1 ORDER BY spawn2_id");
        let db = self.db.clone();
        let rows = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<ZoneStateSpawns>()
                    .get_where(&mut c, &filter)
                    .await
            }
            .await,
            "LoadZoneVariablesState",
        );
        let Some(r) = rows.first() else { return false };
        // LoadZoneVariables: each saved name and value back as a zone variable
        match serde_json::from_str::<BTreeMap<String, String>>(&r.entity_variables) {
            Ok(m) => self.quest_prox.zone_vars.extend(m),
            Err(_) => log!(
                ZoneState,
                "Invalid JSON data for zone [{}]",
                r.entity_variables
            ),
        }
        true
    }

    /// Zone::LoadLootDrops: the lootdrops (and their items) the saved loot names.
    async fn load_state_lootdrops(&mut self, ids: &[u32]) {
        let ids: Vec<u32> = ids.iter().copied().filter(|&i| i > 0).collect();
        if ids.is_empty() {
            return;
        }
        let list = ids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let db = self.db.clone();
        let (drops, entries) = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                let d = db
                    .repo::<Lootdrop>()
                    .get_where(&mut c, &format!("id IN ({list})"))
                    .await?;
                let e = db
                    .repo::<LootdropEntries>()
                    .get_where(&mut c, &format!("lootdrop_id IN ({list})"))
                    .await?;
                Ok((d, e))
            }
            .await,
            "LoadLootDrops",
        );
        self.load_items(entries.iter().map(|e| e.item_id as u32).collect())
            .await;
        if let Some(z) = self.zone.as_mut() {
            let cache = &mut z.spawns.loot;
            for d in drops {
                if !cache.drops.iter().any(|x| x.id == d.id) {
                    cache.drops.push(d);
                }
            }
            for e in entries {
                if !cache
                    .drop_entries
                    .iter()
                    .any(|x| x.lootdrop_id == e.lootdrop_id && x.item_id == e.item_id)
                {
                    cache.drop_entries.push(e);
                }
            }
        }
    }

    /// LoadLootStateData: the saved loot replaces what the NPC has. The
    /// resumed-from-suspend flag is off while it loads, or the loot guards
    /// would drop every saved item (zone_save_state.cpp:335-337).
    pub(crate) async fn load_loot_state(&mut self, n: &mut Npc, data: &str) {
        let was = std::mem::replace(&mut n.resumed_from_suspend, false);
        self.load_loot_state_inner(n, data).await;
        n.resumed_from_suspend = was;
    }

    async fn load_loot_state_inner(&mut self, n: &mut Npc, data: &str) {
        if data.is_empty() {
            // should never happen: roll the NPC's own tables
            log!(
                ZoneState,
                "No loot state data found for NPC [{}], re-rolling",
                n.npc_type.npc_id
            );
            n.loot_items.clear();
            self.npc_add_loot_table(n).await;
            return;
        }
        let Some((coin, entries)) = loot_parse(data) else {
            log!(
                ZoneState,
                "Invalid JSON data for NPC [{}]",
                n.npc_type.npc_id
            );
            return;
        };
        n.loot_coin = Coin::default();
        n.loot_items.clear();
        n.loot_coin = coin;
        for (item_id, lootdrop_id, charges) in entries {
            let Some(item) = self.items.source.get_item(item_id) else {
                continue;
            };
            if lootdrop_id == 0 {
                // dynamically added via AddItem
                crate::loot::npc_add_item(n, &item, charges, true, [0; 6]);
                continue;
            }
            let Some(z) = self.zone.as_ref() else { return };
            let list = z.spawns.loot.drop_entries(lootdrop_id, &self.content);
            if list.is_empty() {
                continue;
            }
            let entry = list
                .into_iter()
                .find(|e| e.item_id as u32 == item_id)
                .unwrap_or_default();
            crate::loot::add_loot_drop(n, &item, &entry);
        }
    }

    /// LoadNPCState: what the saved row says about a spawned NPC.
    async fn load_npc_state(&mut self, nid: u16, s: &ZoneStateSpawns) {
        let Some(mut n) = self.entity.npcs.remove(&nid) else {
            return;
        };
        if s.hp > 0 {
            n.current_hp = s.hp.min(n.max_hp);
        }
        if s.mana > 0 {
            n.mana = s.mana.min(n.max_mana);
        }
        if s.endurance > 0 {
            n.endurance = s.endurance;
        }
        // if these are zero for some reason, the max is restored
        if s.is_corpse == 0 {
            if s.hp == 0 || n.current_hp == 0 {
                n.current_hp = n.max_hp;
            }
            if s.mana == 0 || n.mana == 0 {
                n.mana = n.max_mana;
            }
        }
        if s.grid > 0
            && let Some(z) = self.zone.as_mut()
        {
            let sp = &mut z.spawns;
            n.wp.grid = s.grid as i32;
            crate::movement::assign_waypoints(
                &mut n,
                s.grid as i32,
                s.current_waypoint,
                &sp.grids,
                &sp.grid_entries,
                sp.map.as_ref(),
                sp.random.as_mut(),
            );
        }
        self.load_loot_state(&mut n, &s.loot_data).await;
        n.position = [s.x, s.y, s.z, s.heading];
        n.resumed_from_suspend = true;
        let buffs = (self.rules.b("Zone:StateSaveBuffs") && !s.buffs.is_empty())
            .then(|| buffs_parse(&s.buffs, &n))
            .flatten();
        self.entity.npcs.insert(nid, n);
        if let Some(b) = buffs {
            // NPC::LoadBuffsFromState: the saved buffs fill the slots from the first one
            if let Some(m) = self.entity.mob_mut(nid) {
                if m.buffs.slots.len() < b.len() {
                    m.buffs.slots.resize_with(b.len(), || None);
                }
                for (i, buff) in b.into_iter().enumerate() {
                    m.buffs.slots[i] = Some(buff);
                }
            }
            self.recalculate_buffs(nid);
        }
    }

    /// A saved NPC corpse: made the way a death makes it, from the NPC type and the saved loot.
    pub(crate) async fn restore_state_corpse(&mut self, s: &ZoneStateSpawns) {
        let ms = i64::from(s.decay_in_seconds) * 1000;
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let Some(z) = self.zone.as_mut() else { return };
        let mut table = std::mem::take(&mut z.spawns.npctable);
        let tmp = self
            .db
            .load_npc_types_data(&mut table, s.npc_id, None, disable_last)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable = table;
        }
        let Some(tmp) = tmp else {
            log!(
                ZoneState,
                "Failed to load NPC type data for npc_id [{}]",
                s.npc_id
            );
            return;
        };
        // the C++ builds the NPC (and its LevelScale roll) for a corpse row too, and checks the decay time after it (LoadNPCState)
        let (tmp, level_roll) = self.npc_roll_level(tmp);
        let mut n = Npc::new(tmp, 0, [s.x, s.y, s.z, s.heading], level_roll);
        // LoadNPCState loads the loot (re-rolling it when the row has none) before it looks at the decay time (:336-346)
        self.load_loot_state(&mut n, &s.loot_data).await;
        if ms <= 0 {
            return; // the C++ depops the NPC
        }
        let id = self.entity.get_free_id();
        n.id = id;
        let mut spawn = n.create_spawn_packet(&self.rules);
        spawn.spawn.NPC = 2;
        spawn.spawn.bodytype = 1; // a corpse is BodyType::Humanoid (corpse.cpp:82)
        spawn.spawn.max_hp = 120;
        spawn.spawn.curHp = 0;
        crate::pod::strn0cpy(&mut spawn.spawn.name, &crate::death::corpse_name(&n, b'`'));
        let (loot, _) = crate::corpse::CorpseLoot::from_npc(&mut n, &self.rules, &[]);
        self.entity.corpses.insert(
            id,
            Corpse {
                position: n.position,
                spawn,
                decay: Timer::new(ms as u32),
                loot,
                player: None,
            },
        );
    }

    /// What LoadZoneState reads, all of it before anything spawns: the saved rows, the spawn2 rows
    /// they name and the zone's spawn2 rows; the loot and NPC types they need are cached.
    async fn read_zone_state(&mut self) -> (Vec<ZoneStateSpawns>, Vec<Spawn2Row>, Vec<Spawn2Row>) {
        let short = self.here().0;
        let filter = self.state_where("is_zone = 0 ORDER BY spawn2_id");
        let db = self.db.clone();
        let rows = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<ZoneStateSpawns>()
                    .get_where(&mut c, &filter)
                    .await
            }
            .await,
            "LoadZoneState",
        );
        if !is_zone_state_valid(&rows) {
            return (rows, vec![], vec![]);
        }
        // the lootdrops and items the saved loot names (GetLootdropIds, each once)
        let mut drop_ids: Vec<u32> = Vec::new();
        let mut item_ids: Vec<u32> = Vec::new();
        for s in &rows {
            if let Some((_, entries)) = loot_parse(&s.loot_data) {
                for (item, drop, _) in entries {
                    if !drop_ids.contains(&drop) {
                        drop_ids.push(drop);
                    }
                    item_ids.push(item);
                }
            }
        }
        self.load_state_lootdrops(&drop_ids).await;
        self.load_items(item_ids).await;
        let disable_last = self.rules.b("NPC:DisableLastNames");
        if let Some(z) = self.zone.as_mut() {
            let mut table = std::mem::take(&mut z.spawns.npctable);
            for s in rows.iter().filter(|s| s.is_zone == 0 && s.npc_id > 0) {
                self.db
                    .load_npc_types_data(&mut table, s.npc_id, None, disable_last)
                    .await;
            }
            z.spawns.npctable = table;
        }
        // the base spawn2 rows give the spawn locations
        let ids: Vec<String> = rows
            .iter()
            .filter(|s| s.spawn2_id > 0)
            .map(|s| s.spawn2_id.to_string())
            .collect();
        let db = self.db.clone();
        let zone_short = short;
        let version = self.content_version();
        let crit = self.content.filter_criteria();
        let (spawn2s, zone_spawns) = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                let a = if ids.is_empty() {
                    vec![]
                } else {
                    db.repo::<Spawn2Row>()
                        .get_where(&mut c, &format!("id IN ({})", ids.join(",")))
                        .await?
                };
                let b = db
                    .repo::<Spawn2Row>()
                    .get_where(
                        &mut c,
                        &format!(
                            "TRUE {crit} AND zone = '{zone_short}' AND (version = {version} OR version = -1) "
                        ),
                    )
                    .await?;
                Ok((a, b))
            }
            .await,
            "LoadZoneState spawn2",
        );
        (rows, spawn2s, zone_spawns)
    }

    /// Zone::LoadZoneState: true when a saved state was restored (the normal populate is skipped).
    /// A state that cannot be read is not restored in part: it is kept (`keep_zone_state`) and the
    /// zone populates as without one.
    pub async fn load_zone_state(
        &mut self,
        spawn_times: &BTreeMap<u32, u32>,
        disabled: &[Spawn2Disabled],
    ) -> bool {
        let (zid, inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let short = self.here().0;
        // kept after a failed read: restored later in the run it would be neither cleared nor saved
        // over, and the same loot would be there at every repop and boot
        if self.zone.as_ref().is_some_and(|z| z.spawns.state_kept) {
            return false;
        }
        // Fixed vs C++: it restores what it could read, and the next save then drops the rest
        // (an NPC whose items did not load loses its saved loot for good)
        let mut attempt = 1;
        let (rows, spawn2s, zone_spawns) = loop {
            let (read, unread) = crate::db::unread(self.read_zone_state()).await;
            if !unread || self.db.is_none() {
                break read;
            }
            if attempt == 3 {
                self.keep_zone_state();
                return false;
            }
            attempt += 1;
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        };
        if rows.is_empty() {
            log!(
                Info,
                "No zone state spawns found for zone [{short}] instance [{inst}]"
            );
            return false;
        }
        log!(
            Info,
            "Loading zone state spawns for zone [{short}] instance [{inst}] spawns [{}]",
            rows.len()
        );
        if !is_zone_state_valid(&rows) {
            log!(ZoneState, "Invalid zone state data for zone [{short}]");
            self.clear_zone_state(zid, inst).await;
            return false;
        }
        // the grids are loaded first, and the spawns made below load theirs at once
        if let Some(z) = self.zone.as_mut() {
            z.spawns.initgrids_timer.disable();
        }
        let enabled_of = |id: i32| {
            let mut e = true;
            for d in disabled {
                if d.spawn2_id == id {
                    e = d.disabled == 0;
                }
            }
            e
        };
        // spawn2
        for s in &rows {
            if s.spawngroup_id == 0 || s.is_corpse != 0 || s.is_zone != 0 {
                continue;
            }
            let left = spawn_times.get(&s.spawn2_id).copied().unwrap_or(0);
            let base = spawn2s.iter().find(|b| b.id as u32 == s.spawn2_id);
            if base.is_none() {
                log!(
                    ZoneState,
                    "Failed to load spawn2 data for spawn2_id [{}]",
                    s.spawn2_id
                );
            }
            let pos = base.map_or([s.x, s.y, s.z, s.heading], |b| [b.x, b.y, b.z, b.heading]);
            let spawn_enabled = enabled_of(s.spawn2_id as i32);
            let Some(z) = self.zone.as_mut() else {
                return false;
            };
            let mut sp = Spawn2::new(
                s.spawn2_id,
                s.spawngroup_id,
                pos,
                s.respawn_time,
                s.variance,
                left,
                s.grid,
                s.path_when_zone_idle != 0,
                s.condition_id,
                s.condition_min_value,
                s.enabled != 0 && spawn_enabled,
                s.anim as u8,
                z.spawns.random.as_mut(),
            );
            sp.stored_location = Some([s.x, s.y, s.z, s.heading]);
            if left == 0 && s.npc_id > 0 {
                sp.resumed_npc_id = s.npc_id;
                sp.resumed = true;
                sp.entity_vars = vars_parse(&s.entity_variables);
            }
            z.spawns.spawn2_list.insert(0, sp);
            self.spawn2_process(0).await;
            let nid = self
                .zone
                .as_ref()
                .and_then(|z| z.spawns.spawn2_list.first()?.npc);
            if let Some(nid) = nid {
                self.load_npc_state(nid, s).await;
            }
        }
        // a spawn2 created in the database after the save is added as it is
        let hooks = self.npc_hooks.clone();
        let zone_version = self.zone.as_ref().map_or(0, |z| z.instance_version);
        for b in &zone_spawns {
            let known = rows.iter().any(|s| {
                s.spawn2_id != 0
                    && s.spawngroup_id != 0
                    && s.is_corpse == 0
                    && s.is_zone == 0
                    && b.id as u32 == s.spawn2_id
            });
            if known {
                continue;
            }
            log!(
                ZoneState,
                "Missing spawn2 [{}] in zone state, this NPC spawn was newly created",
                b.id
            );
            let left = spawn_times.get(&(b.id as u32)).copied().unwrap_or(0);
            let mut en = enabled_of(b.id);
            // as PopulateZoneSpawnList loads a row (the saved ones carry what the hook made of them)
            let mut b = b.clone();
            hooks.spawn2_row(&self.rules, zone_version, &mut b, &mut en);
            let Some(z) = self.zone.as_mut() else {
                return false;
            };
            let mut sp = Spawn2::new(
                b.id as u32,
                b.spawngroupID as u32,
                [b.x, b.y, b.z, b.heading],
                b.respawntime as u32,
                b.variance as u32,
                left,
                b.pathgrid as u32,
                b.path_when_zone_idle != 0,
                b._condition as u16,
                b.cond_value as i16,
                en,
                b.animation,
                z.spawns.random.as_mut(),
            );
            sp.stored_location = Some([b.x, b.y, b.z, b.heading]);
            z.spawns.spawn2_list.insert(0, sp);
            self.spawn2_process(0).await;
        }
        // dynamic spawns, quest spawns, triggers, and the corpses
        for s in &rows {
            if s.spawngroup_id > 0 || s.is_zone != 0 {
                continue;
            }
            if s.is_corpse != 0 {
                self.restore_state_corpse(s).await;
                continue;
            }
            // Fixed vs C++: the scripts load before the saved state is read (zone.cpp:1181, :1192), so there a
            // `unique_spawn` of the boot adds one more of its NPC at every restart. One saved row per NPC it made.
            // Events of the spawns above (a zone controller's) may have one waiting: it is made first.
            if self
                .zone
                .as_ref()
                .is_some_and(|z| z.spawns.boot_unique.is_some())
            {
                self.quest_flush_boxed().await;
            }
            if let Some(made) = self
                .zone
                .as_mut()
                .and_then(|z| z.spawns.boot_unique.as_mut())
                && let Some(i) = made.iter().position(|&t| t == s.npc_id)
            {
                made.swap_remove(i);
                continue;
            }
            let disable_last = self.rules.b("NPC:DisableLastNames");
            let Some(z) = self.zone.as_mut() else {
                return false;
            };
            let mut table = std::mem::take(&mut z.spawns.npctable);
            let tmp = self
                .db
                .load_npc_types_data(&mut table, s.npc_id, None, disable_last)
                .await;
            if let Some(z) = self.zone.as_mut() {
                z.spawns.npctable = table;
            }
            let Some(tmp) = tmp else {
                log!(
                    ZoneState,
                    "Failed to load NPC type data for npc_id [{}]",
                    s.npc_id
                );
                continue;
            };
            let loc = [s.x, s.y, s.z, s.heading];
            let (tmp, level_roll) = self.npc_roll_level(tmp);
            let mut n = Npc::new(tmp, 0, loc, level_roll);
            n.save_guard_spot(n.position);
            n.resumed_from_suspend = true;
            self.npc_add_spells(&mut n).await;
            self.npc_add_extra_spells(&mut n).await;
            let nid = self.add_npc(n);
            // LoadNPCStatePreSpawn -> LoadNPCEntityVariables (with Zone:StateSaveEntityVariables)
            if self.rules.b("Zone:StateSaveEntityVariables") {
                for (k, v) in vars_parse(&s.entity_variables) {
                    self.quest_prox.npc_vars.insert((nid, k), v);
                }
            }
            self.load_npc_state(nid, s).await;
        }
        !rows.is_empty()
    }
}

/// LoadNPCBuffs: the saved buff list (`{"buffs": [...]}`); invalid data loads nothing.
fn buffs_parse(data: &str, n: &Npc) -> Option<Vec<Buff>> {
    let Ok(v) = serde_json::from_str::<Value>(data) else {
        log!(
            ZoneState,
            "Invalid JSON data for NPC [{}]",
            n.npc_type.npc_id
        );
        return None;
    };
    let list = v.get("buffs")?.as_array()?;
    list.iter()
        .enumerate()
        .map(|(i, b)| buff_from_json(b, i))
        .collect()
}
