//! The database reads of Handle_Connect_OP_ZoneEntry, off the zone loop (nothing in the C++
//! corresponds to it: there the zone thread blocks on every query).
//!
//! `connect_zone_entry` does what needs the loop (the auth check, the antighost save, the client's
//! identity), starts `read_zone_entry` on a task of its own and returns; the client is waiting for
//! its profile anyway. When the task is done it leaves its result in the mailbox and tells the loop
//! (the "zone_entry" event); `finish_zone_entry` then builds the profile and sends the zone-in
//! packets from memory, as the C++ code after its reads does. Tests without a background writer run
//! the reads inline.
//!
//! Differences from the C++ order: the saved tables (currency, binds, spells, ...) are read before
//! `Hooks::character_loaded`, not after it; the zone-in inventory rows go back to the database
//! through the write-behind queue instead of at once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use eq_db_repos::tables::character_alt_currency::CharacterAltCurrency;
use eq_db_repos::tables::character_alternate_abilities::CharacterAlternateAbilities;
use eq_db_repos::tables::items::Items;

use crate::buffs::Buffs;
use crate::db::Db;
use crate::inventory_db::InventoryRaw;
use crate::pets::SavedPet;
use crate::pod;
use crate::ptimer::PTimers;
use crate::rules::Rules;
use crate::spell_data::Spells;
use crate::structs::emu::{ExtendedProfile_Struct, PlayerProfile_Struct};
use crate::zonedb::{AccountInfo, ZoneEntryRow};
use crate::{Server, log};

/// Everything OP_ZoneEntry reads for one character.
pub struct ZoneEntryReads {
    pub account: AccountInfo,
    pub entry_rows: Vec<ZoneEntryRow>,
    pub pp: Box<PlayerProfile_Struct>,
    pub epp: Box<ExtendedProfile_Struct>,
    pub loaded: bool,
    pub shared_plat: Option<i32>,
    pub buffs: Buffs,
    pub ptimers: PTimers,
    pub factions: HashMap<i32, i32>,
    pub mail_key: (String, String),
    pub entitled: u32,
    /// (currency, binds) loaded
    pub tables: (bool, bool),
    pub aa_rows: Vec<CharacterAlternateAbilities>,
    /// None: the rule is off, nothing was read
    pub pet: Option<Result<Option<SavedPet>, ()>>,
    /// the suspended minion's rows (`Err`: the read failed, which is not "no minion")
    pub suspended_pet: Result<Option<SavedPet>, ()>,
    /// the inventory rows, or why they could not be read
    pub inventory: Result<InventoryRaw, String>,
    /// the `items` rows the inventory and the shared bank name
    pub item_rows: Vec<Items>,
    /// ZoneDatabase::NoRentExpired for the character (read here, used when the inventory is sent)
    pub no_rent_expired: bool,
    /// the character's guild as the database has it (taken in when the zone does not know the
    /// guild yet)
    pub guild: Option<(u32, Option<crate::guilds::Guild>)>,
    /// what LoadClientTaskState reads (None: the task system is off)
    pub tasks: Option<Result<crate::task_manager::TaskRaw, String>>,
    /// `GetCharMaxLevelFromBucket` when `Character:PerCharacterBucketMaxLevel` is on, else 0
    pub client_max_level: u8,
    /// the heroic scaling buckets of the character (`HeroicBonusBucket`), when the rule is on
    pub heroic_buckets: Vec<(String, String)>,
    /// `character_alt_currency` (None: the read failed, and is made again when the balances are sent)
    pub alt_currency: Option<Vec<CharacterAltCurrency>>,
    /// what `complete_connect` reads (None: it reads for itself, as the tests that run the writer inline do)
    pub connect: Option<ConnectReads>,
    /// Why the client is not let in with these reads (None: they are what the tables hold). A query
    /// that failed reads as "no rows": a client that played on with them would have its empty spell
    /// book, pets, skills or coin written over what the tables hold at its next save.
    pub refused: Option<String>,
}

impl ZoneEntryReads {
    /// Why these reads cannot be trusted: `failed` of their queries failed (`db::ENTRY_FAILS` of the
    /// task that ran them), a read gave an error, or the character row is not there.
    pub fn why_refused(&self, failed: u32) -> Option<String> {
        if failed != 0 {
            return Some(format!(
                "{failed} database queries failed during the zone entry reads"
            ));
        }
        // a table that does not exist holds nothing, and nothing can be saved over it
        let lost = |e: &&String| !crate::db::is_missing_table_text(e);
        if let Some(e) = self.inventory.as_ref().err().filter(lost) {
            return Some(format!("the inventory could not be read: {e}"));
        }
        if let Some(e) = self
            .tasks
            .as_ref()
            .and_then(|t| t.as_ref().err())
            .filter(lost)
        {
            return Some(format!("the tasks could not be read: {e}"));
        }
        let disciplines = self
            .connect
            .as_ref()
            .and_then(|c| c.disciplines.as_ref().err());
        if let Some(e) = disciplines.filter(lost) {
            return Some(format!("the disciplines could not be read: {e}"));
        }
        if !self.loaded {
            return Some("the character row was not found".into());
        }
        None
    }
}

/// The group rows of a character: the `group_id` id, its members and the `group_leaders` row.
pub struct GroupReads {
    pub gid: u32,
    pub rows: Vec<eq_db_repos::tables::group_id::GroupId>,
    pub leader: Option<eq_db_repos::tables::group_leaders::GroupLeaders>,
}

/// The reads of `complete_connect` (the zone flags, the disciplines, the group, the guild tribute total) that
/// used to run on the zone thread when the client got ready. A pooled connection under load, or the flush of
/// the group writes, held the whole tick for up to seconds (the soak's `cc: group` and `cc: guild`).
pub struct ConnectReads {
    pub zone_flags: Vec<u32>,
    pub disciplines:
        Result<Vec<eq_db_repos::tables::character_disciplines::CharacterDisciplines>, String>,
    pub group: Option<Option<GroupReads>>,
    /// where the group log was when the reads began (a change of this group or character after it: read again)
    pub group_seq: u64,
    /// `Server::connect_seq` when the reads began: the raid, shared task and dynamic zone reads below are stale
    /// when it moved
    pub seq: u64,
    /// the character's `total_tribute` of the guild tribute zone-in message (a guild member only)
    pub total_tribute: Option<u32>,
    /// the `raid_members` row of the character: its raid id, None for no raid
    pub raid_id: Option<Option<u32>>,
    /// the shared task rows of the zone-in (None: the task system is off)
    pub shared_task: Option<SharedTaskRows>,
    pub dz_lockouts: Vec<crate::dz_db::DzLockout>,
    /// the character's `character_parcels` rows (None: the parcel system is off). A parcel delivery or prune
    /// that arrives after the read moves `connect_seq`, so the rows are read again.
    pub parcels: Option<Vec<eq_db_repos::tables::character_parcels::CharacterParcels>>,
}

#[cfg(test)]
impl ConnectReads {
    /// Nothing read but the shared task's rows.
    pub(crate) fn shared_task_for_test(
        seq: u64,
        task: Vec<Vec<Option<Vec<u8>>>>,
        activities: Vec<Vec<Option<Vec<u8>>>>,
    ) -> Self {
        Self {
            zone_flags: Default::default(),
            disciplines: Err(String::new()),
            group: None,
            group_seq: 0,
            seq,
            total_tribute: None,
            raid_id: None,
            shared_task: Some(SharedTaskRows { task, activities }),
            dz_lockouts: Default::default(),
            parcels: None,
        }
    }
}

/// The raw rows `load_shared_task_state` reads: the character's task, and its activity states.
pub struct SharedTaskRows {
    pub task: Vec<Vec<Option<Vec<u8>>>>,
    pub activities: Vec<Vec<Option<Vec<u8>>>>,
}

/// The zone-in reads of `complete_connect`, on the task: after the character's saves and the group writes.
pub async fn read_connect(
    db: &Db,
    writer: &crate::writer::DbWriter,
    cid: u32,
    name: &str,
    in_guild: bool,
    (group_seq, seq): (u64, u64),
    (task_system, parcels): (bool, bool),
) -> ConnectReads {
    // independent reads, run together: each was a round trip the zone-in waited for in turn
    let (zone_flags, disciplines, group, total_tribute, raid_id, shared_task, dz_lockouts, parcels) = tokio::join!(
        db.zone_flags(cid),
        async {
            let mut conn = db.conn().await.map_err(|e| e.to_string())?;
            db.repo::<eq_db_repos::tables::character_disciplines::CharacterDisciplines>()
                .get_where(&mut conn, &format!("`id` = {cid}"))
                .await
                .map_err(|e| e.to_string())
        },
        async {
            // the rows include the group writes still queued (a join just before the zone-in)
            let _ = writer.hold_at(crate::groups::GROUP_KEY, "group_load").await;
            // None = a read failed
            let gid = crate::groups::db_get_client_group_id(db, name).await?;
            if gid == 0 {
                return Some(None);
            }
            let rows = crate::groups::db_load_members(db, gid).await?;
            let leader = crate::groups::db_get_leader_row(db, gid).await;
            Some(Some(GroupReads { gid, rows, leader }))
        },
        async {
            if !in_guild {
                return None;
            }
            crate::guilds::GuildManager::get_char_info(db, cid)
                .await
                .map(|g| g.total_tribute)
        },
        // Database::GetRaidID
        async {
            use eq_db_repos::tables::raid_members::RaidMembers;
            let mut conn = db.conn().await.ok()?;
            db.repo::<RaidMembers>()
                .get_where(
                    &mut conn,
                    &format!("name = '{}' LIMIT 1", eq_db_repos::escape(name)),
                )
                .await
                .inspect_err(crate::db::note_err)
                .ok()
                .map(|r| r.first().map(|m| m.raidid as u32))
        },
        async {
            if task_system {
                read_shared_task_rows(db, cid).await
            } else {
                None
            }
        },
        db.dz_character_lockouts(cid),
        async {
            if parcels {
                Some(crate::parcels::read_parcel_rows(db, cid).await)
            } else {
                None
            }
        },
    );
    ConnectReads {
        zone_flags,
        disciplines,
        group,
        group_seq,
        seq,
        total_tribute,
        raid_id,
        shared_task,
        dz_lockouts,
        parcels,
    }
}

/// The two reads of `load_shared_task_state`.
/// None when the first read fails (not "no membership": the zone-in then reads again).
pub async fn read_shared_task_rows(db: &Db, cid: u32) -> Option<SharedTaskRows> {
    let t = |n: &str| db.t(n);
    let task = db
        .raw_ok(&format!(
            "SELECT st.id, st.task_id, UNIX_TIMESTAMP(st.accepted_time) FROM {} m JOIN {} st ON st.id = m.shared_task_id              WHERE m.character_id = {cid} LIMIT 1",
            t("shared_task_members"),
            t("shared_tasks")
        ))
        .await?;
    let shared_id = task
        .first()
        .and_then(|r| r.first())
        .and_then(|c| c.as_ref())
        .and_then(|b| String::from_utf8_lossy(b).trim().parse::<i64>().ok());
    let activities = match shared_id {
        Some(shared_id) => {
            db.raw(&format!(
                "SELECT activity_id, done_count, UNIX_TIMESTAMP(completed_time) FROM {} WHERE shared_task_id = {shared_id}",
                t("shared_task_activity_state")
            ))
            .await
        }
        None => vec![],
    };
    Some(SharedTaskRows { task, activities })
}

/// What the task needs from the server, copied.
pub struct ZoneEntryJob {
    pub db: Db,
    pub rules: Rules,
    pub spells: Spells,
    pub cid: u32,
    pub accid: u32,
    /// the character name (latin1 text) for NoRentExpired
    pub name: String,
}

pub async fn read_zone_entry(j: ZoneEntryJob) -> ZoneEntryReads {
    let ZoneEntryJob {
        db,
        rules,
        spells,
        cid,
        accid,
        name,
    } = j;
    let share = rules.b("Character:SharedBankPlat");
    let pet_rule = rules.b("Character:PetZoneWithOwner");
    let task_rule = rules.b("TaskSystem:EnableTaskSystem");
    // Character:PerCharacterQglobalMaxLevel wins over the bucket rule (it is read in finish_zone_entry)
    let heroic_scale = rules.b("Character:HeroicStatsUseDataBucketsToScale");
    let bucket_max_level = rules.b("Character:PerCharacterBucketMaxLevel")
        && !rules.b("Character:PerCharacterQglobalMaxLevel");
    let record_tasks = rules.b("TaskSystem:RecordCompletedTasks");
    let mut pp: Box<PlayerProfile_Struct> = Box::new(pod::zeroed());
    pp.m_player_profile_version = crate::client::CLIENT_VERSION_ROF2 as u32;
    let mut epp: Box<ExtendedProfile_Struct> = Box::new(pod::zeroed());
    let (account, entry_rows, (loaded, tables), shared_plat, buffs, ptimers, factions) = tokio::join!(
        db.load_account(accid),
        db.zone_entry_row(cid),
        async {
            let loaded = db.load_character_data(&rules, cid, &mut pp, &mut epp).await;
            let tables = db.load_character_tables(cid, &spells, &mut pp).await;
            (loaded, tables)
        },
        async {
            if share {
                Some(db.shared_platinum(accid).await)
            } else {
                None
            }
        },
        Buffs::load(&db, &spells, cid),
        PTimers::load(&db, cid, crate::unix_now() as u32),
        crate::combat_data::character_factions(&db, cid),
    );
    let guild_id = entry_rows
        .iter()
        .find_map(|r| r.guild.map(|g| g.0))
        .filter(|g| *g != 0);
    let (
        (inventory, item_rows),
        mail_key,
        entitled,
        aa_rows,
        pet,
        no_rent_expired,
        guild,
        tasks,
        client_max_level,
        heroic_buckets,
        adventure_stats,
        (alt_currency, _),
    ) = tokio::join!(
        read_inventory(&db, cid),
        db.mail_key(cid),
        db.total_time_played(accid),
        crate::aa::load_aa_rows(&db, cid),
        async {
            let pet = if pet_rule {
                Some(crate::pets::load_pet_row(&db, cid, 0).await)
            } else {
                None
            };
            // (read here and not on the zone thread, which stood still for the query at every zone entry)
            (pet, crate::pets::load_pet_row(&db, cid, 1).await)
        },
        db.no_rent_expired(&name),
        async {
            match guild_id {
                Some(g) => Some((g, crate::guilds::GuildManager::read_guild(&db, g).await)),
                None => None,
            }
        },
        async {
            if !task_rule {
                return None;
            }
            Some(match db.conn().await {
                Ok(mut c) => {
                    crate::task_manager::TaskManager::read_client_state_raw(
                        &mut c,
                        &db,
                        cid,
                        record_tasks,
                    )
                    .await
                }
                Err(e) => Err(e.to_string()),
            })
        },
        async {
            if bucket_max_level {
                char_max_level_from_bucket(&db, cid).await
            } else {
                0
            }
        },
        async {
            if heroic_scale {
                // Mob::CheckHeroicBonusesDataBuckets
                db.character_buckets(cid, &HEROIC_BUCKETS).await
            } else {
                vec![]
            }
        },
        // Load AdventureStats (Database::GetAdventureStats) into the profile
        crate::adventure::load_adventure_stats(&db, cid),
        // a failure does not refuse the entry: the balances are asked for again where they are used
        crate::db::unread(crate::alt_currency::load_balances(&db, cid)),
    );
    if let Some(s) = &adventure_stats {
        crate::adventure::apply_adventure_stats(&mut pp, s);
    }
    let (pet, suspended_pet) = pet;
    ZoneEntryReads {
        account,
        entry_rows,
        pp,
        epp,
        loaded,
        shared_plat,
        buffs,
        ptimers,
        factions,
        mail_key,
        entitled,
        tables,
        aa_rows,
        pet,
        suspended_pet,
        inventory,
        item_rows,
        no_rent_expired,
        guild,
        tasks,
        client_max_level,
        heroic_buckets,
        alt_currency,
        connect: None,
        refused: None,
    }
}

/// `Client::GetCharMaxLevelFromBucket`: the numeric value of the character's `CharMaxLevel` bucket, else 0.
/// (`Character:PerCharacterQglobalMaxLevel`, the same from the qglobal `CharMaxLevel`, is `char_max_level_from_qglobal`.)
pub async fn char_max_level_from_bucket(db: &Db, cid: u32) -> u8 {
    let v = db.character_bucket(cid, "CharMaxLevel").await;
    // Strings::IsNumber then ToUnsignedInt cast to uint8
    v.trim().parse::<u64>().map_or(0, |n| n as u8)
}

/// `HeroicBonusBucket` (common/emu_constants.h): the data buckets that scale the heroic stats
pub const HEROIC_BUCKETS: [&str; 20] = [
    "HWIS-MaxMana",
    "HWIS-ManaRegen",
    "HWIS-HealAmt",
    "HINT-MaxMana",
    "HINT-ManaRegen",
    "HINT-SpellDmg",
    "HSTR-MeleeDamage",
    "HSTR-ShieldAC",
    "HSTR-MaxEndurance",
    "HSTR-EnduranceRegen",
    "HSTA-MaxHP",
    "HSTA-HPRegen",
    "HSTA-MaxEndurance",
    "HSTA-EnduranceRegen",
    "HAGI-Avoidance",
    "HAGI-MaxEndurance",
    "HAGI-EnduranceRegen",
    "HDEX-RangedDamage",
    "HDEX-MaxEndurance",
    "HDEX-EnduranceRegen",
];

/// `Client::GetCharMaxLevelFromQGlobal`: the numeric quest global `CharMaxLevel` that applies to the character in
/// the zone (the character's own, or one for everyone), else 0.
pub async fn char_max_level_from_qglobal(db: &Db, cid: u32, zone_id: u32) -> u8 {
    let rows = db
        .raw(&format!(
            "SELECT `value` FROM {} WHERE name = 'CharMaxLevel' AND npcid = 0 AND (charid = 0 OR charid = {cid})              AND (zoneid = 0 OR zoneid = {zone_id}) AND (expdate IS NULL OR expdate > UNIX_TIMESTAMP())              ORDER BY charid DESC, zoneid DESC",
            db.t("quest_globals")
        ))
        .await;
    rows.iter()
        .filter_map(|r| r.first().and_then(|c| c.as_deref()))
        .find_map(|c| String::from_utf8_lossy(c).trim().parse::<u64>().ok())
        .map_or(0, |n| n as u8)
}

/// A zone-in this soon after a database outage waits for every held save, not only the character's.
const AFTER_OUTAGE: std::time::Duration = std::time::Duration::from_secs(60);

/// ClearOldRecastTimestamps, the inventory rows, and the item rows they name.
pub(crate) async fn read_inventory(
    db: &Db,
    cid: u32,
) -> (Result<InventoryRaw, String>, Vec<Items>) {
    let r = async {
        let mut c = db.conn().await?;
        db.clear_old_recast_timestamps(&mut c, cid).await?;
        let mut raw = db.read_inventory_raw(&mut c, cid).await?;
        // `item_rows` takes a connection of its own
        drop(c);
        let items = crate::item_data::item_rows(db, raw.item_ids()).await?;
        let evo: std::collections::HashMap<u32, u32> = items
            .iter()
            .filter(|i| i.evoitem != 0)
            .map(|i| (i.id as u32, i.evoid as u32))
            .collect();
        let mut c = db.conn().await?;
        db.ensure_evolving_rows(&mut c, &mut raw, cid, |id| evo.get(&id).copied())
            .await?;
        Ok::<_, mysql_async::Error>((raw, items))
    }
    .await;
    match r {
        Ok((raw, items)) => (Ok(raw), items),
        Err(e) => (Err(e.to_string()), vec![]),
    }
}

/// The steps of a handler with the time each took; logs them when the whole took long, so a slow
/// zone-in names its slow part (the loop stats only show the handler as one number).
pub struct StepTimer {
    name: &'static str,
    t0: std::time::Instant,
    last: std::time::Instant,
    steps: Vec<(&'static str, u128)>,
}

impl StepTimer {
    pub fn new(name: &'static str) -> StepTimer {
        let now = std::time::Instant::now();
        StepTimer {
            name,
            t0: now,
            last: now,
            steps: vec![],
        }
    }

    /// The step that ends now.
    pub fn step(&mut self, label: &'static str) {
        let now = std::time::Instant::now();
        self.steps
            .push((label, now.duration_since(self.last).as_micros()));
        self.last = now;
    }

    pub fn finish(self) {
        if self.t0.elapsed().as_millis() >= 10 {
            log!(Warning, "{}", self.line());
        }
    }

    /// The whole and its steps, for the log
    pub fn line(&self) -> String {
        let steps: Vec<String> = self
            .steps
            .iter()
            .map(|(l, us)| format!("{l} {:.1} ms", *us as f64 / 1000.0))
            .collect();
        format!(
            "{} took {:.1} ms: {}",
            self.name,
            self.t0.elapsed().as_micros() as f64 / 1000.0,
            steps.join(", ")
        )
    }
}

/// Zone-in read tasks running at once.
pub const MAX_READS: usize = 3;

/// Results waiting for the loop, by (entity id, token).
pub type Mailbox = Arc<Mutex<HashMap<(u16, u64), ZoneEntryReads>>>;

impl Server {
    /// Starts the reads for the client: the loop goes on, and `finish_zone_entry` runs when they are done.
    pub(crate) async fn start_zone_entry_reads(
        &mut self,
        id: u16,
        job: ZoneEntryJob,
        flush_first: bool,
    ) {
        if self.writer.is_sync() || self.db.pool.is_none() {
            // tests: the writer runs inline, so does this
            if flush_first || self.writer.is_shared() {
                let _ = self.writer.hold_at(job.cid, "zone_entry").await;
            }
            self.writer.new_session(job.cid);
            let reads = read_zone_entry(job).await;
            Box::pin(self.finish_zone_entry(id, reads)).await;
            return;
        }
        self.zone_entry_token += 1;
        let token = self.zone_entry_token;
        self.zone_entry_pending.insert(id, token);
        let (mailbox, events, writer, gate) = (
            self.zone_entry_mailbox.clone(),
            self.events.clone(),
            self.writer.clone(),
            self.zone_entry_gate.clone(),
        );
        let cid = job.cid;
        let (db, name) = (job.db.clone(), job.name.clone());
        let seqs = (
            self.group_log.seq(),
            self.connect_seq.load(std::sync::atomic::Ordering::Relaxed),
        );
        let task_system = (
            job.rules.b("TaskSystem:EnableTaskSystem"),
            job.rules.b("Parcel:EnableParcelMerchants"),
        );
        // a character that comes from another zone of this process: that zone's last save first
        let arrival = self
            .handoffs
            .as_ref()
            .map(|h| h.arrival(cid, crate::host::HANDOFF_PATIENCE));
        // on a shared queue the unflushed saves may be another zone's, which this one knows nothing of
        let flush_first = flush_first || writer.is_shared();
        tokio::spawn(async move {
            if let Some(arrival) = arrival
                && !arrival.await
            {
                log!(
                    Warning,
                    "Character [{cid}] is still held by the zone it left after {:?}; reading it as it is",
                    crate::host::HANDOFF_PATIENCE
                );
            }
            // the saves of this character's last session are in the tables before they are read: the
            // login is held through an outage (and after one, for every character's held saves: a
            // shared bank and a trade partner's rows are read too)
            if flush_first {
                let written = if writer.outage_within(AFTER_OUTAGE) {
                    writer.hold_all().await
                } else {
                    writer.hold_at(cid, "zone_entry").await
                };
                if written.is_err() {
                    return;
                }
            }
            writer.new_session(cid);
            let _slot = gate.acquire_owned().await;
            // the task's own count of failed queries says whether a read came back empty because its
            // query failed
            // off the loop, so it may wait for a connection; one refused all the same refuses the entry
            let (mut reads, failed) = crate::db::waiting(crate::db::ENTRY_FAILS.scope(
                std::cell::Cell::new(0),
                async {
                    let mut reads = read_zone_entry(job).await;
                    reads.connect = Some(
                        read_connect(
                            &db,
                            &writer,
                            cid,
                            &name,
                            reads.guild.is_some(),
                            seqs,
                            task_system,
                        )
                        .await,
                    );
                    let failed = crate::db::ENTRY_FAILS.with(std::cell::Cell::get);
                    (reads, failed)
                },
            ))
            .await
            .0;
            reads.refused = reads.why_refused(failed);
            mailbox
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert((id, token), reads);
            let mut b = id.to_le_bytes().to_vec();
            b.extend(token.to_le_bytes());
            let _ = events.send(("zone_entry", crate::servertalk::LinkEvent::Message(0, b)));
        });
    }

    /// The "zone_entry" event: the reads of a client are in the mailbox.
    pub(crate) async fn zone_entry_ready(&mut self, d: &[u8]) {
        let Ok(b) = <[u8; 10]>::try_from(d) else {
            return;
        };
        let id = u16::from_le_bytes([b[0], b[1]]);
        let token = u64::from_le_bytes(b[2..10].try_into().unwrap_or_default());
        let reads = self
            .zone_entry_mailbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(id, token));
        // the client left (or the id was reused) while the task read: nothing to finish
        if self.zone_entry_pending.get(&id) != Some(&token) {
            return;
        }
        self.zone_entry_pending.remove(&id);
        let Some(reads) = reads else { return };
        if self
            .cl(id)
            .is_none_or(|c| c.conn_state != crate::client::ConnState::ReceivedZoneEntry)
        {
            log!(
                Info,
                "zone entry reads of client [{id}] dropped: it is gone"
            );
            return;
        }
        Box::pin(self.finish_zone_entry(id, reads)).await;
    }

    /// The prefetched reads of a client that is zoning in, when no raid, shared task or dynamic zone change
    /// came since they were read (`connect_seq`); None: read for yourself.
    pub(crate) fn fresh_connect(&self, id: u16) -> Option<&ConnectReads> {
        let seq = self.connect_seq.load(std::sync::atomic::Ordering::Relaxed);
        self.zone_in_connect.get(&id).filter(|c| c.seq == seq)
    }

    /// A client left: its pending reads are forgotten.
    pub(crate) fn zone_entry_forget(&mut self, id: u16) {
        self.zone_entry_pending.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ConnState;
    use crate::itest::{dead_db, server};

    /// A client in the zone-in state whose reads are "running": the token is pending and the finished reads are
    /// already in the mailbox, as the task leaves them.
    async fn waiting_client() -> (Server, u16, Vec<u8>) {
        let (mut s, _rx) = server(0, dead_db(), vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
        ));
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        s.cl(id).unwrap().conn_state = ConnState::ReceivedZoneEntry;
        let job = ZoneEntryJob {
            db: s.db.clone(),
            rules: s.rules.clone(),
            spells: s.spells.clone(),
            cid: 7,
            accid: 1,
            name: "Late".into(),
        };
        let reads = read_zone_entry(job).await;
        s.zone_entry_pending.insert(id, 5);
        s.zone_entry_mailbox.lock().unwrap().insert((id, 5), reads);
        let mut event = id.to_le_bytes().to_vec();
        event.extend(5u64.to_le_bytes());
        (s, id, event)
    }

    /// A relogin while the character's saves wait for the database: nothing is read until they are written.
    #[tokio::test]
    async fn a_login_is_held_until_the_characters_waiting_saves_are_written() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (mut s, id, _) = waiting_client().await;
        s.zone_entry_mailbox.lock().unwrap().clear();
        let job = ZoneEntryJob {
            db: s.db.clone(),
            rules: s.rules.clone(),
            spells: s.spells.clone(),
            cid: 7,
            accid: 1,
            name: "Late".into(),
        };
        s.db = crate::pool_tests::nowhere();
        s.writer = crate::writer::DbWriter::new(s.db.clone());
        let (back, written) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (b, w) = (back.clone(), written.clone());
        s.writer
            .submit(7, move |_| {
                let (b, w) = (b.clone(), w.clone());
                async move {
                    if b.load(Ordering::SeqCst) {
                        w.store(true, Ordering::SeqCst);
                    } else {
                        crate::db::note_fail();
                    }
                }
            })
            .await;
        s.start_zone_entry_reads(id, job, true).await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(s.zone_entry_mailbox.lock().unwrap().is_empty(), "held");
        back.store(true, Ordering::SeqCst);
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            while s.zone_entry_mailbox.lock().unwrap().is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("read");
        assert!(written.load(Ordering::SeqCst), "after the save");
    }

    /// The balances read with the zone-in's other tables are those the last zone wrote, however long its save
    /// job waits in the queue.
    #[tokio::test]
    async fn the_balances_of_a_zone_in_are_read_after_the_waiting_saves() {
        crate::itest::with_scratch(&[("character_alt_currency", "1=0")], |db| async move {
            let (mut s, _rx) = server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
            ));
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.alt_currency_list = Some(vec![(5, 9001)]);
            let old = s.client_new("127.0.0.1:1".parse().unwrap());
            let c = s.cl(old).unwrap();
            (c.character_id, c.alt_currency_loaded) = (7, true);
            s.writer
                .submit(7, |_| {
                    tokio::time::sleep(std::time::Duration::from_millis(300))
                })
                .await;
            s.add_alt_currency(old, 5, 25).await;

            let id = s.client_new("127.0.0.1:2".parse().unwrap());
            let c = s.cl(id).unwrap();
            (c.character_id, c.conn_state) = (7, ConnState::ReceivedZoneEntry);
            let job = ZoneEntryJob {
                db,
                rules: s.rules.clone(),
                spells: s.spells.clone(),
                cid: 7,
                accid: 1,
                name: "Rich".into(),
            };
            s.start_zone_entry_reads(id, job, true).await;
            let reads = tokio::time::timeout(std::time::Duration::from_secs(15), async {
                loop {
                    if let Some((_, r)) = s.zone_entry_mailbox.lock().unwrap().drain().next() {
                        break r;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("read");
            s.alt_currency_zone_in(id, reads.alt_currency).await;
            let c = s.cl(id).unwrap();
            assert!(c.alt_currency_loaded);
            assert_eq!(c.alt_currency.get(&5), Some(&25));
        })
        .await;
    }

    /// The codex review's question: the client disconnects while its zone-in reads run. The late completion must find
    /// the client gone: no entity, no leftover result, no pending token.
    #[tokio::test]
    async fn reads_that_finish_after_the_client_left_are_dropped() {
        let (mut s, id, event) = waiting_client().await;
        s.client_destroy(id).await;
        assert!(
            s.zone_entry_pending.is_empty(),
            "the token goes with the client"
        );
        s.zone_entry_ready(&event).await;
        assert!(s.cl(id).is_none(), "no client came back");
        assert!(s.entity.npcs.is_empty() && s.entity.corpses.is_empty());
        assert!(
            s.zone_entry_mailbox.lock().unwrap().is_empty(),
            "the finished reads are taken out of the mailbox, not leaked"
        );
        assert!(!s.zone_entry_pending.contains_key(&id));
    }

    /// The id was reused by another client that has its own reads: the old ones are dropped, the new ones stay.
    #[tokio::test]
    async fn reads_of_a_reused_id_do_not_finish_the_new_client() {
        let (mut s, id, event) = waiting_client().await;
        // the new owner of the id has asked for its own reads (token 6)
        s.zone_entry_pending.insert(id, 6);
        s.zone_entry_ready(&event).await;
        assert_eq!(
            s.zone_entry_pending.get(&id),
            Some(&6),
            "the new token waits on"
        );
        assert_eq!(
            s.cl(id).map(|c| c.conn_state),
            Some(ConnState::ReceivedZoneEntry),
            "the new client was not finished with another character's reads"
        );
        assert!(s.zone_entry_mailbox.lock().unwrap().is_empty());
    }

    /// Reads whose queries failed are not what the tables hold: the task counts its own failed queries
    /// (and no one else's), and a client with such reads is sent away before anything of it is taken in,
    /// so that no later save writes the empty reads over the character.
    #[tokio::test]
    async fn a_client_whose_reads_failed_is_refused_and_nothing_of_it_is_saved() {
        let (mut s, id, _) = waiting_client().await;
        let job = ZoneEntryJob {
            db: s.db.clone(),
            rules: s.rules.clone(),
            spells: s.spells.clone(),
            cid: 7,
            accid: 1,
            name: "Late".into(),
        };
        // a query that fails outside the task's scope is not counted for it
        crate::db::note_fail();
        let (mut reads, failed) = crate::db::ENTRY_FAILS
            .scope(std::cell::Cell::new(0), async {
                let before = crate::db::ENTRY_FAILS.with(std::cell::Cell::get);
                assert_eq!(before, 0, "the count starts with the task");
                let reads = read_zone_entry(job).await;
                (reads, crate::db::ENTRY_FAILS.with(std::cell::Cell::get))
            })
            .await;
        assert!(failed > 0, "the dead database failed the reads");
        reads.refused = reads.why_refused(failed);
        let why = reads.refused.clone().expect("refused");
        assert!(why.contains("database queries failed"), "{why}");
        s.cl(id).unwrap().character_id = 7;
        Box::pin(s.finish_zone_entry(id, reads)).await;
        let c = s.cl(id).unwrap();
        assert_eq!(c.client_state, crate::client::ClientState::Kicked);
        assert!(!c.client_data_loaded && !c.data_loaded && !c.currency_loaded);
        assert_eq!(
            c.conn_state,
            ConnState::ReceivedZoneEntry,
            "it got no further"
        );
        assert!(c.outbox.is_empty(), "nothing was sent to it");
    }

    /// The connect reads run together: their failed queries still count for the zone-in's task, so a client
    /// with such reads is refused.
    #[tokio::test]
    async fn failed_connect_reads_are_counted() {
        let (s, _id, _) = waiting_client().await;
        let failed = crate::db::ENTRY_FAILS
            .scope(std::cell::Cell::new(0), async {
                let c = read_connect(&s.db, &s.writer, 7, "Late", true, (0, 0), (true, true)).await;
                assert!(c.disciplines.is_err() && c.group.is_none() && c.raid_id.is_none());
                crate::db::ENTRY_FAILS.with(std::cell::Cell::get)
            })
            .await;
        assert!(failed >= 3, "{failed}");
    }

    /// A `calc_max_hp` formula that scales the hit points with a rising maximum, on the stock one: the hit points follow a maximum that rises.
    struct RaisesWithMax;

    impl eq_formulas::Formulas for RaisesWithMax {
        type M = eq_formulas::Mob;
        type R = eq_formulas::Rules;

        fn calc_max_hp(
            &self,
            m: &eq_formulas::Mob,
            r: &eq_formulas::Rules,
            rows: &[eq_formulas::stats::BaseData],
        ) -> eq_formulas::stats::Pool {
            let mut p = eq_formulas::vanilla_formulas().calc_max_hp(m, r, rows);
            if m.max_hp > 0 && p.max > m.max_hp {
                p.current = (p.max as f64 * m.current_hp as f64 / m.max_hp as f64) as i64;
            }
            p
        }
    }

    /// A zone-in of a level 20 warrior wearing 1000 hit points on the head and 1000 and a worn SE_TotalHP 180 on the chest,
    /// saved at `cur_hp`: the (hit points, maximum) it comes in with.
    async fn zone_in_with_worn_hp(raises_with_max: bool, cur_hp: u32) -> (i64, i64) {
        use eq_db_repos::tables::{inventory::Inventory, items::Items};
        let (mut s, id, _) = waiting_client().await;
        let job = ZoneEntryJob {
            db: s.db.clone(),
            rules: s.rules.clone(),
            spells: s.spells.clone(),
            cid: 7,
            accid: 1,
            name: "Late".into(),
        };
        if raises_with_max {
            s.rules.formulas = crate::rules::FormulaHandle(std::sync::Arc::new(RaisesWithMax));
            std::sync::Arc::make_mut(&mut s.combat_data).formulas = s.rules.formulas.clone();
        }
        let mut reads = read_zone_entry(job).await;
        reads.refused = None;
        // SE_TotalHP 180 as a worn effect, 1000 hit points on the head and the chest
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(422, 69, 180, 0, false));
        let item = |id: i32, slot_bit: i32, fx: i32| Items {
            id,
            Name: format!("hp{id}"),
            slots: slot_bit,
            classes: 0xffff,
            races: 0xffff,
            hp: 1000,
            worneffect: fx,
            worntype: if fx != 0 { 2 } else { 0 },
            wornlevel: 10,
            ..Items::default()
        };
        reads.item_rows = vec![item(9001, 4, 0), item(9002, 131_072, 422)];
        reads.inventory = Ok(crate::inventory_db::InventoryRaw {
            rows: [(2, 9001), (17, 9002)]
                .into_iter()
                .map(|(slot, item)| Inventory {
                    character_id: 7,
                    slot_id: slot,
                    item_id: item,
                    charges: 1,
                    ..Inventory::default()
                })
                .collect(),
            evolving: vec![],
            timestamps: Default::default(),
            bank_account: 1,
            bank_rows: vec![],
        });
        reads.pp.level = 20;
        reads.pp.class_ = 1;
        reads.pp.race = 1;
        reads.pp.cur_hp = cur_hp;
        reads.pp.lastlogin = crate::unix_now() as u32;
        s.cl(id).unwrap().character_id = 7;
        Box::pin(s.finish_zone_entry(id, reads)).await;
        let c = s.cl(id).unwrap();
        assert_eq!(c.vitals.worn_fx.len(), 1, "the worn effect is resolved");
        (c.combat_hp(), c.max_hp)
    }

    /// `Client::CalcBonuses` at the zone-in (client_packet.cpp:1655-1656) is one calculation with the worn items and their
    /// worn effects, after `GetInventory` (:1360) and before `SetHP` (:1667): saved hit points between the maximum without
    /// the worn effects and the full one come back as they were. The worn effects used to be resolved after `set_hp`, which
    /// clamped them 180 short.
    #[tokio::test]
    async fn the_zone_in_keeps_the_saved_hit_points_with_worn_effects_on_the_maximum() {
        let (_, max) = zone_in_with_worn_hp(false, 100_000).await;
        let (hp, _) = zone_in_with_worn_hp(false, (max - 90) as u32).await;
        assert_eq!(hp, max - 90, "the saved hit points come back as they were");
        // a `calc_max_hp` formula whose hit points follow a rising maximum is not moved by a later calculation either
        assert_eq!(zone_in_with_worn_hp(true, 1500).await.0, 1500);
    }

    /// What `why_refused` goes by, one cause at a time.
    #[tokio::test]
    async fn the_refusal_names_its_cause() {
        let (s, _id, _) = waiting_client().await;
        let job = ZoneEntryJob {
            db: s.db.clone(),
            rules: s.rules.clone(),
            spells: s.spells.clone(),
            cid: 7,
            accid: 1,
            name: "Late".into(),
        };
        let mut r = read_zone_entry(job).await;
        r.inventory = Ok(Default::default());
        r.tasks = None;
        r.connect = None;
        r.loaded = true;
        assert_eq!(
            r.why_refused(0),
            None,
            "reads that are what the tables hold"
        );
        assert!(r.why_refused(3).unwrap().starts_with("3 database queries"));
        r.loaded = false;
        assert_eq!(
            r.why_refused(0).as_deref(),
            Some("the character row was not found")
        );
        r.loaded = true;
        r.tasks = Some(Err("gone".into()));
        assert_eq!(
            r.why_refused(0).as_deref(),
            Some("the tasks could not be read: gone")
        );
        r.inventory = Err("away".into());
        assert_eq!(
            r.why_refused(0).as_deref(),
            Some("the inventory could not be read: away")
        );
        // a table that does not exist holds nothing and takes no save: not a reason
        let gone = "Server error: `ERROR 1146 (42S02): Table 'peq.character_tasks' doesn't exist'";
        r.inventory = Ok(Default::default());
        r.tasks = Some(Err(gone.into()));
        assert_eq!(r.why_refused(0), None);
        let e = mysql_async::Error::Server(mysql_async::ServerError {
            code: 1146,
            message: "Table 'peq.character_tasks' doesn't exist".into(),
            state: "42S02".into(),
        });
        assert!(crate::db::is_missing_table(&e));
        assert!(crate::db::is_missing_table_text(&format!("{e}")), "{e}");
        let counted = crate::db::ENTRY_FAILS
            .scope(std::cell::Cell::new(0), async {
                crate::db::note_err(&e);
                let missing = crate::db::ENTRY_FAILS.with(std::cell::Cell::get);
                crate::db::note_err(&mysql_async::Error::Server(mysql_async::ServerError {
                    code: 1213,
                    message: "Deadlock found".into(),
                    state: "40001".into(),
                }));
                (missing, crate::db::ENTRY_FAILS.with(std::cell::Cell::get))
            })
            .await;
        assert_eq!(counted, (0, 1), "only the query that lost data is counted");
    }

    /// Prefetched reads that found nothing (no group, no raid, no shared task, no lockouts).
    fn nothing_read(s: &Server) -> ConnectReads {
        ConnectReads {
            zone_flags: vec![],
            disciplines: Ok(vec![]),
            group: Some(None),
            group_seq: s.group_log.seq(),
            seq: s.connect_seq.load(std::sync::atomic::Ordering::Relaxed),
            total_tribute: None,
            raid_id: Some(None),
            shared_task: None,
            dz_lockouts: vec![],
            parcels: None,
        }
    }

    /// The prefetched parcel rows are used at the client's ready; a delivery or prune after the read makes them stale.
    #[tokio::test]
    async fn prefetched_parcels_are_used_unless_a_delivery_came_after() {
        use eq_db_repos::tables::character_parcels::CharacterParcels;
        let (mut s, id, _) = waiting_client().await;
        let row = |slot: u32| CharacterParcels {
            slot_id: slot,
            item_id: 1001,
            ..Default::default()
        };
        let mut c = nothing_read(&s);
        c.parcels = Some(vec![row(1), row(2)]);
        s.zone_in_connect.insert(id, c);
        // the database is dead: only the prefetch can answer
        s.load_parcels(id).await;
        assert_eq!(s.cl(id).unwrap().parcel.count, 2);
        // a delivery arrives after the read
        s.parcel_rows_changed();
        s.cl(id).unwrap().parcel.count = 7;
        s.load_parcels(id).await;
        assert_eq!(
            s.cl(id).unwrap().parcel.count,
            0,
            "stale rows are not used: the live read (dead here) answers"
        );
    }

    /// A change that names the character (a join from another zone) makes what was read stale: the connect reads
    /// again (it waits for the group queue here); a change of some other group does not.
    #[tokio::test]
    async fn a_change_of_its_own_group_makes_the_prefetched_group_stale() {
        let (mut s, id, _) = waiting_client().await;
        s.cl(id).unwrap().name = b"Late".to_vec();
        s.writer.set_sync(false);
        let (go, gate) = tokio::sync::watch::channel(false);
        s.writer
            .submit(crate::groups::GROUP_KEY, move |_| {
                let mut gate = gate.clone();
                async move {
                    let _ = gate.wait_for(|open| *open).await;
                }
            })
            .await;
        s.zone_in_connect.insert(id, nothing_read(&s));
        // another group changed: still no wait
        s.group_log.note(99, 5, "Somebody");
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            s.client_connect_group(id),
        )
        .await
        .expect("a change of another group does not make it stale");
        // this character joined a group elsewhere: read again, which waits for the queue
        s.group_log.note(7, 0, "late");
        let waits = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            s.client_connect_group(id),
        )
        .await;
        assert!(waits.is_err(), "its own change makes the prefetch stale");
        let _ = go.send(true);
    }

    /// The soak's `cc: group` stall: the group reads of `complete_connect` waited for the group shard of the write
    /// queue on the zone thread (3.5 s under 50 bots). With the reads taken at zone entry they must not.
    #[tokio::test]
    async fn the_group_connect_does_not_wait_for_the_group_write_queue() {
        let (mut s, id, _) = waiting_client().await;
        s.writer.set_sync(false);
        // a write on the group shard that has not finished
        let (go, gate) = tokio::sync::watch::channel(false);
        s.writer
            .submit(crate::groups::GROUP_KEY, move |_| {
                let mut gate = gate.clone();
                async move {
                    let _ = gate.wait_for(|open| *open).await;
                }
            })
            .await;
        // without the prefetched reads the connect flushes that shard: it waits (the old behaviour)
        let waits = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            s.client_connect_group(id),
        )
        .await;
        assert!(waits.is_err(), "the live read waits for the group writes");
        // with them (the character is in no group) it goes on at once
        s.zone_in_connect.insert(id, nothing_read(&s));
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            s.client_connect_group(id),
        )
        .await
        .expect("the group connect did not wait for the write queue");
        let _ = go.send(true);
    }

    /// `Client::CompleteConnect` (client_packet.cpp:977): with a shared task the member list is asked of world at
    /// every zone-in. Before, only when the character's own task row was missing, so the window had no members.
    #[tokio::test]
    async fn a_zone_in_with_a_shared_task_asks_for_its_members() {
        let (mut s, id, _) = waiting_client().await;
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        s.rules.set("TaskSystem:EnableTaskSystem", "true");
        s.cl(id).unwrap().tasks.active_shared_task.task_id = 7;
        let row = ["99", "7", "1"]
            .map(|v| Some(v.as_bytes().to_vec()))
            .to_vec();
        let mut c = nothing_read(&s);
        c.shared_task = Some(SharedTaskRows {
            task: vec![row],
            activities: vec![],
        });
        s.zone_in_connect.insert(id, c);
        s.load_shared_task_state(id).await;
        let mut asked = false;
        while let Ok(f) = rx.try_recv() {
            let (op, _) = eq_servertalk::parse_message(&f[5..]).unwrap();
            asked |= op == crate::shared_tasks::OP_SHARED_TASK_REQUEST_MEMBERLIST;
        }
        assert!(asked);
    }

    /// `Client::CompleteConnect` (client_packet.cpp:1622, `Group::LearnMembers`): the zone's group is what the rows
    /// say. Before, a cached member kept the id 0 it was learned with from another zone (leaving then deleted the
    /// wrong rows), a member who had left stayed, and so did an old leader.
    #[tokio::test]
    async fn a_zone_in_reads_the_group_as_the_rows_have_it() {
        use eq_db_repos::tables::group_id::GroupId;
        use eq_db_repos::tables::group_leaders::GroupLeaders;
        let (mut s, id, _) = waiting_client().await;
        s.cl(id).unwrap().name = b"Back".to_vec();
        let mut g = crate::groups::Group::new(7, "Old".into());
        for n in ["Old", "Back", "Gone"] {
            g.add_member(n.into(), 0, false);
        }
        s.groups.groups.insert(7, g);
        let row = |name: &str, character_id| GroupId {
            group_id: 7,
            name: name.into(),
            character_id,
            ..Default::default()
        };
        let mut c = nothing_read(&s);
        c.group = Some(Some(GroupReads {
            gid: 7,
            rows: vec![row("Old", 1), row("Back", 2)],
            leader: Some(GroupLeaders {
                gid: 7,
                leadername: "Back".into(),
                ..Default::default()
            }),
        }));
        s.zone_in_connect.insert(id, c);
        s.client_connect_group(id).await;
        let g = &s.groups.groups[&7];
        assert_eq!(g.leader_name, "Back");
        let got: Vec<_> = g
            .members
            .iter()
            .map(|m| (m.name.as_str(), m.character_id))
            .collect();
        assert_eq!(got, [("Old", 1), ("Back", 2)]);
    }

    /// A character the rows have in no group (world drops them at a fresh login after a crash) is in none of the
    /// zone's groups either. Before, it stayed a member there: refused invites and took a share of experience.
    #[tokio::test]
    async fn a_zone_in_with_no_group_row_leaves_the_cached_group() {
        let (mut s, id, _) = waiting_client().await;
        s.cl(id).unwrap().name = b"Back".to_vec();
        let mut g = crate::groups::Group::new(7, "Old".into());
        for n in ["Old", "Back"] {
            g.add_member(n.into(), 0, false);
        }
        s.groups.groups.insert(7, g);
        s.zone_in_connect.insert(id, nothing_read(&s));
        s.client_connect_group(id).await;
        assert!(s.groups.get_group_by_client_name("Back").is_none());
    }
}
