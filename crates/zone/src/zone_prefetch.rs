//! The reads of Handle_Connect_OP_ZoneEntry that do not need the zone loop (nothing in the C++
//! corresponds to it: there the zone thread blocks on each query).
//!
//! When world admits a client (ServerOP_ZoneIncClient) a background task reads the character's
//! account, profile, buffs, timers, factions, saved tables, AA rows and pet. OP_ZoneEntry then only
//! awaits the finished task. The result is dropped (and the reads run inline, as before) when a save
//! of that character was queued since the reads started, a client of that name is still here, or
//! the result is older than `MAX_AGE`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use eq_db_repos::tables::character_alternate_abilities::CharacterAlternateAbilities;
use tokio::task::JoinHandle;

use crate::Server;
use crate::buffs::Buffs;
use crate::db::Db;
use crate::pets::SavedPet;
use crate::pod;
use crate::ptimer::PTimers;
use crate::rules::Rules;
use crate::spell_data::Spells;
use crate::structs::emu::{ExtendedProfile_Struct, PlayerProfile_Struct};
use crate::zonedb::{AccountInfo, ZoneEntryRow};

const MAX_AGE: Duration = Duration::from_secs(120);

pub struct Prefetched {
    /// the character's save jobs submitted when the reads started (after the flush)
    pub submitted: u64,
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
    pub tables: (bool, bool),
    pub aa_rows: Vec<CharacterAlternateAbilities>,
    /// None: the rule is off, nothing was read
    pub pet: Option<Option<SavedPet>>,
}

/// Everything above, read together. `pp` starts zeroed with the RoF2 profile version, as the
/// zone-in leaves the client's profile.
pub async fn read_all(
    db: &Db,
    rules: &Rules,
    spells: &Spells,
    cid: u32,
    accid: u32,
    submitted: u64,
) -> Prefetched {
    let share = rules.b("Character:SharedBankPlat");
    let pet_rule = rules.b("Character:PetZoneWithOwner");
    let mut pp: Box<PlayerProfile_Struct> = Box::new(pod::zeroed());
    pp.m_player_profile_version = crate::client::CLIENT_VERSION_ROF2 as u32;
    let mut epp: Box<ExtendedProfile_Struct> = Box::new(pod::zeroed());
    let (account, entry_rows, (loaded, tables), shared_plat, buffs, ptimers, factions) = tokio::join!(
        db.load_account(accid),
        db.zone_entry_row(cid),
        async {
            let loaded = db.load_character_data(rules, cid, &mut pp, &mut epp).await;
            let tables = db.load_character_tables(cid, spells, &mut pp).await;
            (loaded, tables)
        },
        async {
            if share {
                Some(db.shared_platinum(accid).await)
            } else {
                None
            }
        },
        Buffs::load(db, spells, cid),
        PTimers::load(db, cid, crate::unix_now() as u32),
        crate::combat_data::character_factions(db, cid),
    );
    let (mail_key, entitled, aa_rows, pet) = tokio::join!(
        db.mail_key(cid),
        db.total_time_played(accid),
        crate::aa::load_aa_rows(db, cid),
        async {
            if pet_rule {
                Some(crate::pets::load_pet_info_of(db, cid).await)
            } else {
                None
            }
        },
    );
    Prefetched {
        submitted,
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
    }
}

#[derive(Default)]
pub struct PrefetchTable {
    tasks: HashMap<u32, (Instant, JoinHandle<Prefetched>)>,
}

impl Server {
    /// ServerOP_ZoneIncClient admitted `cid`: start reading its zone-in data.
    pub(crate) fn start_prefetch(&mut self, cid: u32, accid: u32) {
        // tests run the writer inline: a save is never "since the reads started"
        // RUSTZONE_NO_PREFETCH: the inline reads, to compare in the soak
        if self.writer.is_sync()
            || self.db.pool.is_none()
            || std::env::var_os("RUSTZONE_NO_PREFETCH").is_some()
        {
            return;
        }
        let now = Instant::now();
        self.prefetch
            .tasks
            .retain(|_, (t, h)| now.duration_since(*t) < MAX_AGE || !h.is_finished());
        if let Some((_, old)) = self.prefetch.tasks.remove(&cid) {
            old.abort();
        }
        let (db, rules, spells, writer) = (
            self.db.clone(),
            self.rules.clone(),
            self.spells.clone(),
            self.writer.clone(),
        );
        let h = tokio::spawn(async move {
            // the last session's saves are in the tables before they are read
            writer.flush_at(cid, "prefetch").await;
            let submitted = writer.submitted(cid);
            read_all(&db, &rules, &spells, cid, accid, submitted).await
        });
        self.prefetch.tasks.insert(cid, (now, h));
    }

    /// The prefetched reads for `cid`, if they are still good.
    pub(crate) async fn take_prefetch(&mut self, cid: u32, ghost: bool) -> Option<Prefetched> {
        let (t, h) = self.prefetch.tasks.remove(&cid)?;
        if ghost || self.saves_unflushed.contains(&cid) || t.elapsed() > MAX_AGE {
            h.abort();
            return None;
        }
        let p = h.await.ok()?;
        if p.submitted != self.writer.submitted(cid) {
            return None;
        }
        Some(p)
    }
}
