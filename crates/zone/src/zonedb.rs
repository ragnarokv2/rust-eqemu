//! The character loads and saves of zone/zonedb.cpp (ZoneDatabase::LoadCharacter*, SaveCharacterData,
//! SaveCharacterCurrency, SaveCharacterBinds), common/database.cpp (SetIngame) and
//! common/shareddb.cpp (GetMailKey, GetSharedPlatinum, GetTotalTimeEntitledOnAccount), on the
//! generated eq-db-repos tables. Every index the C++ takes from a row is bounds-checked here (the
//! C++ writes past the arrays for a bad row).

use std::collections::HashMap;

use eq_db_repos::Repo;
use eq_db_repos::tables::account::Account;
use eq_db_repos::tables::character_bandolier::CharacterBandolier;
use eq_db_repos::tables::character_bind::CharacterBind;
use eq_db_repos::tables::character_currency::CharacterCurrency;
use eq_db_repos::tables::character_data::CharacterData;
use eq_db_repos::tables::character_languages::CharacterLanguages;
use eq_db_repos::tables::character_leadership_abilities::CharacterLeadershipAbilities;
use eq_db_repos::tables::character_material::CharacterMaterial;
use eq_db_repos::tables::character_memmed_spells::CharacterMemmedSpells;
use eq_db_repos::tables::character_potionbelt::CharacterPotionbelt;
use eq_db_repos::tables::character_skills::CharacterSkills;
use eq_db_repos::tables::character_spells::CharacterSpells;
use eq_db_repos::tables::character_tribute::CharacterTribute;
use eq_db_repos::tables::zone_flags::ZoneFlags;
use eq_db_repos::{latin1_encode, now};

use crate::db::{Db, R, cell, is_missing_table, note_refused, ok};
use crate::pod::{strcpy, strn0cpy};
use crate::rules::Rules;
use crate::structs::emu::{ExtendedProfile_Struct, PlayerProfile_Struct};
use crate::{log, strings};

/// EQ::spells::SPELL_GEM_COUNT, SPELLBOOK_SIZE, MAX_PP_SKILL, MAX_PP_LANGUAGE,
/// EQ::profile::BANDOLIERS_SIZE / BANDOLIER_ITEM_COUNT / POTION_BELT_SIZE
pub const SPELL_GEM_COUNT: usize = 12;
pub const SPELLBOOK_SIZE: usize = 720;
pub const MAX_PP_SKILL: usize = 100;
pub const MAX_PP_LANGUAGE: usize = 28;
pub const BANDOLIERS_SIZE: usize = 20;
pub const BANDOLIER_ITEM_COUNT: usize = 4;
pub const POTION_BELT_SIZE: usize = 5;

pub use crate::spell_data::Spells;

fn set_name(dst: &mut [i8], s: &str) {
    strcpy(dst, &latin1_encode(s));
}

/// What OP_ZoneEntry loads besides the profile.
#[derive(Default, Clone, Debug)]
pub struct AccountInfo {
    pub found: bool,
    pub name: Vec<u8>,
    pub ls_id: Vec<u8>,
    pub status: i16,
    pub lsaccount_id: u32,
    pub gmspeed: bool,
    pub revoked: bool,
    pub hideme: bool,
    pub time_creation: u32,
    pub invulnerable: bool,
    pub flymode: u8,
    pub karma: u32,
}

/// The custom select of Handle_Connect_OP_ZoneEntry (character_data LEFT JOIN guild_members).
#[derive(Default, Clone, Debug)]
pub struct ZoneEntryRow {
    pub lfp: i32,
    pub lfg: i32,
    pub first_login: Option<u32>,
    pub guild: Option<(u32, Option<i32>, Option<bool>)>,
    pub exp_enabled: bool,
    pub extra_haste: i32,
    pub illusion_block: bool,
    pub ingame: Option<bool>,
}

impl Db {
    pub(crate) fn rp<T: eq_db_repos::Entity>(&self) -> Repo<T> {
        self.repo::<T>()
    }

    /// AccountRepository::FindOne for OP_ZoneEntry.
    pub async fn load_account(&self, account_id: u32) -> AccountInfo {
        let r: R<Account> = async {
            let mut c = self.conn().await?;
            self.rp::<Account>()
                .find_one(&mut c, account_id as i32)
                .await
        }
        .await;
        let a = ok(r, "AccountRepository::FindOne");
        AccountInfo {
            found: a.id > 0,
            name: latin1_encode(&a.name),
            ls_id: latin1_encode(&a.ls_id),
            status: a.status as i16,
            lsaccount_id: a.lsaccount_id,
            gmspeed: a.gmspeed != 0,
            revoked: a.revoked != 0,
            hideme: a.hideme != 0,
            time_creation: a.time_creation,
            invulnerable: a.invulnerable != 0,
            flymode: a.flymode as u8,
            karma: a.karma,
        }
    }

    pub async fn zone_entry_row(&self, cid: u32) -> Vec<ZoneEntryRow> {
        let sql = format!(
            "SELECT `lfp`, `lfg`, `xtargets`, `first_login`, `guild_id`, `rank`, `exp_enabled`, `tribute_enable`, `extra_haste`, `illusion_block`, `ingame` FROM `{}` LEFT JOIN `{}` ON `id` = `char_id` WHERE `id` = {cid}",
            self.t("character_data"),
            self.t("guild_members")
        );
        self.raw(&sql)
            .await
            .iter()
            .map(|row| {
                let s = |i| cell(row, i);
                let guild = s(4).filter(|g| strings::to_int(g) > 0).map(|g| {
                    (
                        strings::to_int(&g) as u32,
                        s(5).map(|v| strings::to_int(&v)),
                        s(7).map(|v| strings::to_bool(&v)),
                    )
                });
                ZoneEntryRow {
                    lfp: s(0).map_or(0, |v| strings::to_int(&v)),
                    lfg: s(1).map_or(0, |v| strings::to_int(&v)),
                    first_login: s(3).map(|v| strings::to_unsigned_int(&v)),
                    guild,
                    // Strings::ToBool(nullptr) would crash the C++; a NULL is false here
                    exp_enabled: s(6).is_some_and(|v| strings::to_bool(&v)),
                    extra_haste: s(8).map_or(0, |v| strings::to_int(&v)),
                    illusion_block: s(9).is_some_and(|v| strings::to_bool(&v)),
                    ingame: s(10).map(|v| strings::to_bool(&v)),
                }
            })
            .collect()
    }

    /// Database::SetIngame: FindOne, set ingame, UpdateOne.
    pub async fn set_ingame(&self, cid: u32, ingame: u8) {
        let r: R<()> = async {
            let mut c = self.conn().await?;
            let repo = self.rp::<CharacterData>();
            let mut e = repo.find_one(&mut c, cid).await?;
            e.ingame = ingame;
            repo.update_one(&mut c, &e).await?;
            Ok(())
        }
        .await;
        ok(r, "SetIngame");
    }

    /// SharedDatabase::GetSharedPlatinum
    pub async fn shared_platinum(&self, account_id: u32) -> i32 {
        let rows = self
            .raw(&format!(
                "SELECT sharedplat FROM {} WHERE id = {account_id}",
                self.t("account")
            ))
            .await;
        rows.first()
            .and_then(|r| cell(r, 0))
            .map_or(0, |v| strings::to_int(&v))
    }

    /// SharedDatabase::AddSharedPlatinum: the account's shared bank platinum changes by `amount` (in one
    /// statement: two characters of the account in two zones do not overwrite each other)
    pub async fn add_shared_platinum(&self, account_id: u32, amount: i64) {
        self.raw(&format!(
            "UPDATE {} SET sharedplat = sharedplat + ({amount}) WHERE id = {account_id}",
            self.t("account")
        ))
        .await;
    }

    /// SharedDatabase::GetMailKey: (mail_key, mail_key_full). The C++ substr(8) throws on a key
    /// shorter than 8; that gives an empty short key here.
    pub async fn mail_key(&self, cid: u32) -> (String, String) {
        let rows = self
            .raw(&format!(
                "SELECT `mailkey` FROM `{}` WHERE `id`='{cid}' LIMIT 1",
                self.t("character_data")
            ))
            .await;
        let Some(full) = rows.first().and_then(|r| cell(r, 0)) else {
            return Default::default();
        };
        (full.get(8..).unwrap_or("").to_string(), full)
    }

    /// CharacterDataRepository::GetTotalTimePlayed: `SUM(time_played)` of the account, read with
    /// Strings::ToUnsignedInt (0 when the sum does not fit 32 bits or the query fails)
    pub async fn total_time_played(&self, account_id: u32) -> u32 {
        self.raw(&format!(
            "SELECT SUM(`time_played`) FROM `{}` WHERE `account_id` = {account_id}",
            self.t("character_data")
        ))
        .await
        .first()
        .and_then(|r| cell(r, 0))
        .map_or(0, |v| strings::to_unsigned_int(&v))
    }

    /// Item names for the bandolier and potion belt (database.GetItem(id)->Name).
    /// shortcut: read from the items table instead of the items shared memory.
    pub async fn item_names(&self, ids: &[u32]) -> HashMap<u32, Vec<u8>> {
        if ids.is_empty() {
            return HashMap::new();
        }
        let list: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
        self.raw(&format!(
            "SELECT id, Name FROM {} WHERE id IN ({})",
            self.t("items"),
            list.join(",")
        ))
        .await
        .iter()
        .filter_map(|r| {
            let id = strings::to_unsigned_int(&cell(r, 0)?);
            Some((id, latin1_encode(&cell(r, 1).unwrap_or_default())))
        })
        .collect()
    }

    /// Client::LoadZoneFlags
    pub async fn zone_flags(&self, cid: u32) -> Vec<u32> {
        let r: R<Vec<ZoneFlags>> = async {
            let mut c = self.conn().await?;
            self.rp::<ZoneFlags>()
                .get_where(&mut c, &format!("`charID` = {cid}"))
                .await
        }
        .await;
        ok(r, "LoadZoneFlags")
            .iter()
            .map(|f| f.zoneID as u32)
            .collect()
    }

    /// The character_data value of a data bucket for this character (Mob::GetBucket).
    /// shortcut: only the character scope and the expiry check of DataBucket::GetData, no
    /// bucket cache.
    pub async fn character_bucket(&self, cid: u32, key: &str) -> String {
        let rows = self
            .raw(&format!(
                "SELECT `value` FROM {} WHERE `key` = '{}' AND `character_id` = {cid} AND (`expires` = 0 OR `expires` > {}) LIMIT 1",
                self.t("data_buckets"),
                eq_db_repos::escape(key),
                now()
            ))
            .await;
        rows.first().and_then(|r| cell(r, 0)).unwrap_or_default()
    }

    /// The character's data buckets of these keys as (key, value) (`DataBucket::GetData` for each, unexpired ones only).
    pub async fn character_buckets(&self, cid: u32, keys: &[&str]) -> Vec<(String, String)> {
        let list: Vec<String> = keys
            .iter()
            .map(|k| format!("'{}'", eq_db_repos::escape(k)))
            .collect();
        let rows = self
            .raw(&format!(
                "SELECT `key`, `value` FROM {} WHERE `character_id` = {cid} AND `key` IN ({}) AND (`expires` = 0 OR `expires` > {})",
                self.t("data_buckets"),
                list.join(","),
                now()
            ))
            .await;
        rows.iter()
            .filter_map(|r| Some((cell(r, 0)?, cell(r, 1).unwrap_or_default())))
            .collect()
    }

    /// ZoneDatabase::LoadCharacterData. False when there is no such character.
    pub async fn load_character_data(
        &self,
        rules: &Rules,
        cid: u32,
        pp: &mut PlayerProfile_Struct,
        epp: &mut ExtendedProfile_Struct,
    ) -> bool {
        let r: R<CharacterData> = async {
            let mut c = self.conn().await?;
            self.rp::<CharacterData>().find_one(&mut c, cid).await
        }
        .await;
        let e = ok(r, "CharacterDataRepository::FindOne");
        if e.id == 0 {
            return false;
        }
        set_name(&mut pp.name, &e.name);
        set_name(&mut pp.last_name, &e.last_name);
        set_name(&mut pp.title, &e.title);
        set_name(&mut pp.suffix, &e.suffix);
        pp.gender = e.gender as u32;
        pp.race = e.race as u32;
        pp.class_ = e.class_ as u32;
        pp.level = e.level;
        pp.deity = e.deity;
        pp.birthday = e.birthday;
        pp.lastlogin = e.last_login;
        pp.timePlayedMin = e.time_played;
        pp.pvp = e.pvp_status;
        pp.level2 = e.level2;
        pp.anon = e.anon;
        pp.gm = e.gm;
        pp.intoxication = e.intoxication;
        pp.haircolor = e.hair_color;
        pp.beardcolor = e.beard_color;
        pp.eyecolor1 = e.eye_color_1;
        pp.eyecolor2 = e.eye_color_2;
        pp.hairstyle = e.hair_style;
        pp.beard = e.beard;
        pp.ability_time_seconds = e.ability_time_seconds;
        pp.ability_number = e.ability_number;
        pp.ability_time_minutes = e.ability_time_minutes;
        pp.ability_time_hours = e.ability_time_hours;
        pp.exp = e.exp;
        pp.points = e.points;
        pp.mana = e.mana;
        pp.cur_hp = e.cur_hp;
        pp.STR = e.str;
        pp.STA = e.sta;
        pp.CHA = e.cha;
        pp.DEX = e.dex;
        pp.INT = e.int_;
        pp.AGI = e.agi;
        pp.WIS = e.wis;
        pp.face = e.face as u8;
        pp.y = e.y;
        pp.x = e.x;
        pp.z = e.z;
        pp.heading = e.heading;
        pp.pvp2 = e.pvp2;
        pp.pvptype = e.pvp_type;
        pp.autosplit = e.autosplit_enabled;
        pp.zone_change_count = e.zone_change_count;
        pp.drakkin_heritage = e.drakkin_heritage;
        pp.drakkin_tattoo = e.drakkin_tattoo;
        pp.drakkin_details = e.drakkin_details;
        pp.toxicity = e.toxicity as i32;
        pp.hunger_level = e.hunger_level as i32;
        pp.thirst_level = e.thirst_level as i32;
        pp.ability_up = e.ability_up;
        pp.zone_id = e.zone_id as u16;
        pp.zoneInstance = e.zone_instance as u16;
        pp.leadAAActive = e.leadership_exp_on as u32;
        pp.ldon_points_guk = i32::try_from(e.ldon_points_guk).unwrap_or(i32::MAX).max(0);
        pp.ldon_points_mir = i32::try_from(e.ldon_points_mir).unwrap_or(i32::MAX).max(0);
        pp.ldon_points_mmc = i32::try_from(e.ldon_points_mmc).unwrap_or(i32::MAX).max(0);
        pp.ldon_points_ruj = i32::try_from(e.ldon_points_ruj).unwrap_or(i32::MAX).max(0);
        pp.ldon_points_tak = i32::try_from(e.ldon_points_tak).unwrap_or(i32::MAX).max(0);
        pp.ldon_points_available = i32::try_from(e.ldon_points_available)
            .unwrap_or(i32::MAX)
            .max(0);
        pp.tribute_time_remaining = e.tribute_time_remaining;
        pp.showhelm = e.show_helm;
        pp.career_tribute_points = e.career_tribute_points;
        pp.tribute_points = e.tribute_points;
        pp.tribute_active = e.tribute_active;
        pp.endurance = e.endurance;
        pp.group_leadership_exp = e.group_leadership_exp;
        pp.raid_leadership_exp = e.raid_leadership_exp;
        pp.group_leadership_points = e.group_leadership_points;
        pp.raid_leadership_points = e.raid_leadership_points;
        pp.air_remaining = e.air_remaining;
        pp.PVPKills = e.pvp_kills;
        pp.PVPDeaths = e.pvp_deaths;
        pp.PVPCurrentPoints = e.pvp_current_points;
        pp.PVPCareerPoints = e.pvp_career_points;
        pp.PVPBestKillStreak = e.pvp_best_kill_streak;
        pp.PVPWorstDeathStreak = e.pvp_worst_death_streak;
        pp.PVPCurrentKillStreak = e.pvp_current_kill_streak;
        pp.aapoints_spent = e.aa_points_spent;
        pp.expAA = e.aa_exp;
        pp.aapoints = e.aa_points;
        pp.groupAutoconsent = e.group_auto_consent;
        pp.raidAutoconsent = e.raid_auto_consent;
        pp.guildAutoconsent = e.guild_auto_consent;
        pp.RestTimer = e.RestTimer;
        pp.char_id = e.id;
        epp.aa_effects = e.e_aa_effects;
        epp.perAA = e.e_percent_to_aa;
        epp.expended_aa = e.e_expended_aa_spent;
        epp.last_invsnapshot_time = e.e_last_invsnapshot;
        epp.next_invsnapshot_time = e
            .e_last_invsnapshot
            .wrapping_add((rules.i("Character:InvSnapshotMinIntervalM") as u32).wrapping_mul(60));
        true
    }

    /// LoadCharacterMemmedSpells, SpellBook, Languages, LeadershipAbilities, Skills, Currency,
    /// MaterialColor, Bandolier, PotionBelt, BindPoint: the rows OP_ZoneEntry reads into the PP.
    /// Each loader is independent, as in the C++: a failed query leaves its part as an empty
    /// result would. Returns which saved tables loaded (currency, binds), so Save skips the rest.
    pub async fn load_character_tables(
        &self,
        cid: u32,
        spells: &Spells,
        pp: &mut PlayerProfile_Struct,
    ) -> (bool, bool) {
        let w = |extra: &str| format!("`id` = {cid}{extra}");
        let mem = self
            .rows::<CharacterMemmedSpells>(&w(" ORDER BY `slot_id`"))
            .await;
        let book = self
            .rows::<CharacterSpells>(&w(" ORDER BY `slot_id`"))
            .await;
        let langs = self
            .rows::<CharacterLanguages>(&w(" ORDER BY `lang_id`"))
            .await;
        let lead = self.rows::<CharacterLeadershipAbilities>(&w("")).await;
        let skills = self
            .rows::<CharacterSkills>(&w(" ORDER BY `skill_id`"))
            .await;
        // LoadCharacterTribute: GetWhere(character_id = ...), no order
        let tributes = self
            .rows::<CharacterTribute>(&format!("`character_id` = {cid}"))
            .await;
        let cur: R<CharacterCurrency> = async {
            let mut c = self.conn().await?;
            self.rp::<CharacterCurrency>().find_one(&mut c, cid).await
        }
        .await;
        let cur_ok = cur.is_ok();
        let cur = ok(cur, "CharacterCurrencyRepository::FindOne");
        let mat = self.rows::<CharacterMaterial>(&w(" LIMIT 9")).await;
        let band = self
            .rows::<CharacterBandolier>(&w(&format!(" LIMIT {BANDOLIERS_SIZE}")))
            .await;
        let belt = self
            .rows::<CharacterPotionbelt>(&w(&format!(" LIMIT {POTION_BELT_SIZE}")))
            .await;
        let binds = self.rows::<CharacterBind>(&w(" LIMIT 5")).await;
        let binds_ok = binds.is_ok();
        let tributes = ok(tributes, "LoadCharacterTribute");
        let (mem, book, langs, lead, skills, mat, band, belt, binds) = (
            ok(mem, "LoadCharacterMemmedSpells"),
            ok(book, "LoadCharacterSpellBook"),
            ok(langs, "LoadCharacterLanguages"),
            ok(lead, "LoadCharacterLeadershipAbilities"),
            ok(skills, "LoadCharacterSkills"),
            ok(mat, "LoadCharacterMaterialColor"),
            ok(band, "LoadCharacterBandolier"),
            ok(belt, "LoadCharacterPotionBelt"),
            ok(binds, "LoadCharacterBindPoint"),
        );
        // order as Handle_Connect_OP_ZoneEntry: bandolier, bind, material, potion belt, currency,
        // (character data before this call), skills, spell book, memmed spells, languages, leadership
        let mut ids: Vec<u32> = band.iter().map(|b| b.item_id).collect();
        ids.extend(belt.iter().map(|b| b.item_id));
        let names = self.item_names(&ids).await;

        for b in pp.bandoliers.iter_mut() {
            b.Name[0] = 0;
            for it in b.Items.iter_mut() {
                it.ID = 0;
                it.Icon = 0;
                it.Name[0] = 0;
            }
        }
        for e in &band {
            let (bi, si) = (e.bandolier_id as usize, e.bandolier_slot as usize);
            if bi >= BANDOLIERS_SIZE || si >= BANDOLIER_ITEM_COUNT {
                continue;
            }
            let item = &mut pp.bandoliers[bi].Items[si];
            match names.get(&e.item_id) {
                Some(n) => {
                    item.ID = e.item_id;
                    item.Icon = e.icon;
                    strn0cpy(&mut item.Name, n);
                }
                None => {
                    item.ID = 0;
                    item.Icon = 0;
                    item.Name[0] = 0;
                }
            }
            // strncpy(Name, bandolier_name, 32)
            set_name(&mut pp.bandoliers[bi].Name, &e.bandolier_name);
        }
        for e in &binds {
            if !(0..=4).contains(&e.slot) {
                continue;
            }
            let b = &mut pp.binds[e.slot as usize];
            b.zone_id = e.zone_id as u32;
            b.instance_id = e.instance_id;
            b.x = e.x;
            b.y = e.y;
            b.z = e.z;
            b.heading = e.heading;
        }
        for e in &mat {
            let Some(t) = pp.item_tint.Slot.get_mut(e.slot as usize) else {
                continue;
            };
            t.Color = u32::from_le_bytes([e.blue, e.green, e.red, e.use_tint]);
        }
        for it in pp.potionbelt.Items.iter_mut() {
            it.Icon = 0;
            it.ID = 0;
            it.Name[0] = 0;
        }
        for e in &belt {
            let Some(n) = names.get(&e.item_id) else {
                continue;
            };
            let Some(it) = pp.potionbelt.Items.get_mut(e.potion_id as usize) else {
                continue;
            };
            it.ID = e.item_id;
            it.Icon = e.icon;
            strn0cpy(&mut it.Name, n);
        }
        if cur.id != 0 {
            pp.platinum = cur.platinum as i32;
            pp.platinum_bank = cur.platinum_bank as i32;
            pp.platinum_cursor = cur.platinum_cursor as i32;
            pp.gold = cur.gold as i32;
            pp.gold_bank = cur.gold_bank as i32;
            pp.gold_cursor = cur.gold_cursor as i32;
            pp.silver = cur.silver as i32;
            pp.silver_bank = cur.silver_bank as i32;
            pp.silver_cursor = cur.silver_cursor as i32;
            pp.copper = cur.copper as i32;
            pp.copper_bank = cur.copper_bank as i32;
            pp.copper_cursor = cur.copper_cursor as i32;
            pp.currentRadCrystals = cur.radiant_crystals;
            pp.careerRadCrystals = cur.career_radiant_crystals;
            pp.currentEbonCrystals = cur.ebon_crystals;
            pp.careerEbonCrystals = cur.career_ebon_crystals;
        }
        pp.skills = [0; MAX_PP_SKILL];
        for e in &skills {
            if (e.skill_id as usize) < MAX_PP_SKILL {
                pp.skills[e.skill_id as usize] = e.value as u32;
            }
        }
        // LoadCharacterTribute: every slot TRIBUTE_NONE (0xFFFFFFFF), tier 0, then the saved ones
        let mut trib = [crate::structs::emu::Tribute_Struct {
            tribute: u32::MAX,
            tier: 0,
        }; 5];
        for (slot, e) in trib
            .iter_mut()
            .zip(tributes.iter().filter(|e| e.tribute != u32::MAX))
        {
            *slot = crate::structs::emu::Tribute_Struct {
                tribute: e.tribute,
                tier: e.tier as u32,
            };
        }
        pp.tributes = trib;
        let mut book_ids = [u32::MAX; SPELLBOOK_SIZE];
        for e in &book {
            // the C++ accepts slot 720 (ValueWithin is inclusive) and writes past spell_book
            if (e.slot_id as usize) < SPELLBOOK_SIZE && spells.is_valid(e.spell_id as u32) {
                book_ids[e.slot_id as usize] = e.spell_id as u32;
            }
        }
        pp.spell_book = book_ids;
        let mut gems = [u32::MAX; SPELL_GEM_COUNT];
        for e in &mem {
            if (e.slot_id as usize) < SPELL_GEM_COUNT && spells.is_valid(e.spell_id as u32) {
                gems[e.slot_id as usize] = e.spell_id as u32;
            }
        }
        pp.mem_spells = gems;
        // Handle_Connect_OP_ZoneEntry: `if (m_pp.mem_spells[z] >= SPDAT_RECORDS) UnmemSpell(z, false)`: LoadCharacterMemmedSpells
        // leaves UINT32_MAX in every gem whose row is not an IsValidSpell, so the saved row of such a gem goes (the C++ also
        // deletes the rows of the empty gems: nothing there). Not with partial spell data (a block that failed to load, which the
        // C++ cannot reach: its one SELECT is all or nothing): the valid spells of the missing block would lose their gems.
        if !spells.is_empty() && spells.failed_reads == 0 {
            let stale: Vec<u16> = mem
                .iter()
                .filter(|e| {
                    (e.slot_id as usize) < SPELL_GEM_COUNT && !spells.is_valid(e.spell_id as u32)
                })
                .map(|e| e.slot_id)
                .collect();
            if !stale.is_empty()
                && let Ok(mut c) = self.conn().await
            {
                for slot in stale {
                    ok(
                        self.repo::<CharacterMemmedSpells>()
                            .delete_where(&mut c, &format!("id = {cid} AND slot_id = {slot}"))
                            .await,
                        "DeleteCharacterMemorizedSpell",
                    );
                }
            }
        }
        // LoadCharacterLanguages returns early (keeping what was there) when there are no rows
        if !langs.is_empty() {
            pp.languages = [0; MAX_PP_LANGUAGE];
            for e in &langs {
                if (e.lang_id as usize) < MAX_PP_LANGUAGE {
                    pp.languages[e.lang_id as usize] = e.value as u8;
                }
            }
        }
        for e in &lead {
            let mut ranks = pp.leader_abilities.ranks;
            if let Some(r) = ranks.get_mut(e.slot as usize) {
                *r = e.rank_ as u32;
            }
            pp.leader_abilities.ranks = ranks;
        }
        (cur_ok, binds_ok)
    }

    /// Repository::GetWhere for one loader.
    async fn rows<T: eq_db_repos::Entity>(&self, where_filter: &str) -> R<Vec<T>> {
        let mut c = self.conn().await?;
        self.rp::<T>().get_where(&mut c, where_filter).await
    }

    /// ZoneDatabase::SaveCharacterData: FindOne, overwrite the profile fields, ReplaceOne.
    #[allow(clippy::too_many_arguments)]
    pub async fn save_character_data(
        &self,
        cid: u32,
        account_id: u32,
        pp: &PlayerProfile_Struct,
        epp: &ExtendedProfile_Struct,
        exp_enabled: bool,
        _mail_key_full: &str,
        illusion_block: bool,
    ) -> bool {
        // If this is ever zero - the client hasn't fully loaded and potentially crashed during zone
        if account_id == 0 {
            return false;
        }
        let s = |a: &[i8]| eq_db_repos::latin1_decode(&crate::pod::cstr(a));
        let r: R<bool> = async {
            let mut c = self.conn().await?;
            let repo = self.rp::<CharacterData>();
            let mut e = repo.find_one(&mut c, cid).await?;
            if e.id == 0 {
                return Ok(false);
            }
            e.id = cid;
            e.account_id = account_id as i32;
            e.name = s(&pp.name);
            e.last_name = s(&pp.last_name);
            e.gender = pp.gender as u8;
            e.race = pp.race as u16;
            e.class_ = pp.class_ as u8;
            e.level = pp.level;
            e.deity = pp.deity;
            e.birthday = pp.birthday;
            // never back: a save of this row alone holds the value as loaded, older than the entry's stamp.
            // A value ahead of the clock is from before it stepped back: kept, it would drop every later save
            e.last_login = if i64::from(e.last_login) <= eq_db_repos::now() {
                e.last_login.max(pp.lastlogin)
            } else {
                pp.lastlogin
            };
            e.time_played = pp.timePlayedMin;
            e.pvp_status = pp.pvp;
            e.level2 = pp.level2;
            e.anon = pp.anon;
            e.gm = pp.gm;
            e.intoxication = pp.intoxication;
            e.hair_color = pp.haircolor;
            e.beard_color = pp.beardcolor;
            e.eye_color_1 = pp.eyecolor1;
            e.eye_color_2 = pp.eyecolor2;
            e.hair_style = pp.hairstyle;
            e.beard = pp.beard;
            e.ability_time_seconds = pp.ability_time_seconds;
            e.ability_number = pp.ability_number;
            e.ability_time_minutes = pp.ability_time_minutes;
            e.ability_time_hours = pp.ability_time_hours;
            e.title = s(&pp.title);
            e.suffix = s(&pp.suffix);
            e.exp = pp.exp;
            e.exp_enabled = exp_enabled as u8;
            e.points = pp.points;
            e.mana = pp.mana;
            e.cur_hp = pp.cur_hp;
            e.str = pp.STR;
            e.sta = pp.STA;
            e.cha = pp.CHA;
            e.dex = pp.DEX;
            e.int_ = pp.INT;
            e.agi = pp.AGI;
            e.wis = pp.WIS;
            e.face = pp.face as u32;
            e.y = pp.y;
            e.x = pp.x;
            e.z = pp.z;
            e.heading = pp.heading;
            e.pvp2 = pp.pvp2;
            e.pvp_type = pp.pvptype;
            e.autosplit_enabled = pp.autosplit;
            e.zone_change_count = pp.zone_change_count;
            e.drakkin_heritage = pp.drakkin_heritage;
            e.drakkin_tattoo = pp.drakkin_tattoo;
            e.drakkin_details = pp.drakkin_details;
            e.toxicity = pp.toxicity as u32;
            e.hunger_level = pp.hunger_level as u32;
            e.thirst_level = pp.thirst_level as u32;
            e.ability_up = pp.ability_up;
            e.zone_id = pp.zone_id as u32;
            e.zone_instance = pp.zoneInstance as u32;
            e.leadership_exp_on = pp.leadAAActive as u8;
            e.ldon_points_guk = pp.ldon_points_guk as u32;
            e.ldon_points_mir = pp.ldon_points_mir as u32;
            e.ldon_points_mmc = pp.ldon_points_mmc as u32;
            e.ldon_points_ruj = pp.ldon_points_ruj as u32;
            e.ldon_points_tak = pp.ldon_points_tak as u32;
            e.ldon_points_available = pp.ldon_points_available as u32;
            e.tribute_time_remaining = pp.tribute_time_remaining;
            e.show_helm = pp.showhelm;
            e.career_tribute_points = pp.career_tribute_points;
            e.tribute_points = pp.tribute_points;
            e.tribute_active = pp.tribute_active;
            e.endurance = pp.endurance;
            e.group_leadership_exp = pp.group_leadership_exp;
            e.raid_leadership_exp = pp.raid_leadership_exp;
            e.group_leadership_points = pp.group_leadership_points;
            e.raid_leadership_points = pp.raid_leadership_points;
            e.air_remaining = pp.air_remaining;
            e.pvp_kills = pp.PVPKills;
            e.pvp_deaths = pp.PVPDeaths;
            e.pvp_current_points = pp.PVPCurrentPoints;
            e.pvp_career_points = pp.PVPCareerPoints;
            e.pvp_best_kill_streak = pp.PVPBestKillStreak;
            e.pvp_worst_death_streak = pp.PVPWorstDeathStreak;
            e.pvp_current_kill_streak = pp.PVPCurrentKillStreak;
            e.aa_points_spent = pp.aapoints_spent;
            e.aa_exp = pp.expAA;
            e.aa_points = pp.aapoints;
            e.group_auto_consent = pp.groupAutoconsent;
            e.raid_auto_consent = pp.raidAutoconsent;
            e.guild_auto_consent = pp.guildAutoconsent;
            e.RestTimer = pp.RestTimer;
            e.e_aa_effects = epp.aa_effects;
            e.e_percent_to_aa = epp.perAA;
            e.e_expended_aa_spent = epp.expended_aa;
            e.e_last_invsnapshot = epp.last_invsnapshot_time;
            // Fixed vs C++: the row's current mailkey is kept. World writes a fresh key at every
            // enter-world; the save of the previous (lingering or kicked) session wrote the key it
            // loaded at zone-in back over it, and UCS refused the new session's chat connection.
            e.illusion_block = illusion_block as u8;
            Ok(repo.replace_one(&mut c, &e).await? != 0)
        }
        .await;
        let done = ok(r, "SaveCharacterData");
        if !done {
            log!(Error, "Failed to save character data for ID [{cid}].");
        }
        done
    }

    /// The `character_currency` row of ZeroPlayerProfileCurrency + SaveCharacterCurrency.
    pub(crate) fn currency_row(cid: u32, pp: &mut PlayerProfile_Struct) -> CharacterCurrency {
        macro_rules! zero_neg {
            ($($f:ident),*) => { $( if pp.$f < 0 { pp.$f = 0; } )* };
        }
        zero_neg!(
            copper,
            silver,
            gold,
            platinum,
            copper_bank,
            silver_bank,
            gold_bank,
            platinum_bank,
            platinum_cursor,
            gold_cursor,
            silver_cursor,
            copper_cursor
        );
        CharacterCurrency {
            id: cid,
            platinum: pp.platinum as u32,
            gold: pp.gold as u32,
            silver: pp.silver as u32,
            copper: pp.copper as u32,
            platinum_bank: pp.platinum_bank as u32,
            gold_bank: pp.gold_bank as u32,
            silver_bank: pp.silver_bank as u32,
            copper_bank: pp.copper_bank as u32,
            platinum_cursor: pp.platinum_cursor as u32,
            gold_cursor: pp.gold_cursor as u32,
            silver_cursor: pp.silver_cursor as u32,
            copper_cursor: pp.copper_cursor as u32,
            radiant_crystals: pp.currentRadCrystals,
            career_radiant_crystals: pp.careerRadCrystals,
            ebon_crystals: pp.currentEbonCrystals,
            career_ebon_crystals: pp.careerEbonCrystals,
        }
    }

    /// ZoneDatabase::SaveCharacterCurrency (after ZeroPlayerProfileCurrency).
    pub async fn save_character_currency(&self, cid: u32, pp: &mut PlayerProfile_Struct) {
        let e = Self::currency_row(cid, pp);
        let r: R<u64> = async {
            let mut c = self.conn().await?;
            self.rp::<CharacterCurrency>().replace_one(&mut c, &e).await
        }
        .await;
        ok(r, "SaveCharacterCurrency");
    }

    /// SaveCharacterCurrency and the account's `sharedplat` change of the same coin move as one
    /// transaction: a crash or a failed write between the two must not take platinum out of one place
    /// without putting it into the other. A failed write rolls both back (the writer then runs it again).
    /// The change is relative, so it carries an id (`move_id`), written in the same transaction: a run after
    /// a COMMIT whose reply was lost finds it and changes nothing.
    pub async fn save_character_currency_and_shared_platinum(
        &self,
        cid: u32,
        pp: &mut PlayerProfile_Struct,
        account_id: u32,
        change: i64,
        move_id: u64,
    ) {
        use eq_db_repos::repo::query_affected;
        let e = Self::currency_row(cid, pp);
        let (buckets, key) = (self.t("data_buckets"), format!("rust-coin-{move_id}"));
        let forget = format!("DELETE FROM {buckets} WHERE `key` = '{key}'");
        let r: R<u64> = async {
            let mut c = self.conn().await?;
            // the pool does not reset a connection it takes back: this one, until the transaction
            // has ended, so that no exit (a failed statement, a cut attempt) hands on an open one
            c.reset_connection(true);
            query_affected(&mut c, "START TRANSACTION").await?;
            // no row: an earlier run of this move was committed (the insert waits for one still open)
            let new = query_affected(
                &mut c,
                &format!(
                    "INSERT IGNORE INTO {buckets} (`key`, value, expires) \
                     VALUES ('{key}', '', UNIX_TIMESTAMP() + 604800)"
                ),
            )
            .await?;
            if new == 0 {
                query_affected(&mut c, "ROLLBACK").await?;
                c.reset_connection(false);
                forget_later(c, forget);
                return Ok(0);
            }
            let w: R<u64> = async {
                query_affected(
                    &mut c,
                    &format!(
                        "UPDATE {} SET sharedplat = sharedplat + ({change}) WHERE id = {account_id}",
                        self.t("account")
                    ),
                )
                .await?;
                self.rp::<CharacterCurrency>().replace_one(&mut c, &e).await
            }
            .await;
            query_affected(&mut c, if w.is_ok() { "COMMIT" } else { "ROLLBACK" }).await?;
            c.reset_connection(false);
            // the id has done its work once the reply to COMMIT is here
            if w.is_ok() {
                forget_later(c, forget);
            }
            w
        }
        .await;
        // no `data_buckets`: the move was not made, and will not be at the next try either
        if r.as_ref().is_err_and(is_missing_table) {
            note_refused();
        }
        ok(r, "SaveCharacterCurrency");
    }

    /// Coin onto the purse of a character this zone does not hold. Relative, so it carries an id
    /// (`move_id`), which the statement that adds the coin marks used: a run after a reply that was lost
    /// adds nothing.
    pub async fn add_character_copper(&self, cid: u32, cp: u64, move_id: u64) {
        use eq_db_repos::repo::query_affected;
        let (buckets, key) = (self.t("data_buckets"), format!("rust-coin-{move_id}"));
        let forget = format!("DELETE FROM {buckets} WHERE `key` = '{key}'");
        let r: R<()> = async {
            let mut c = self.conn().await?;
            query_affected(
                &mut c,
                &format!(
                    "INSERT IGNORE INTO {buckets} (`key`, value, expires) \
                     VALUES ('{key}', '', UNIX_TIMESTAMP() + 604800)"
                ),
            )
            .await?;
            query_affected(
                &mut c,
                &format!(
                    "UPDATE {} c, {buckets} b SET c.copper = c.copper + {cp}, b.value = '1' \
                     WHERE c.id = {cid} AND b.`key` = '{key}' AND b.value = ''",
                    self.t("character_currency")
                ),
            )
            .await?;
            forget_later(c, forget);
            Ok(())
        }
        .await;
        // no `data_buckets`: the coin was not added, and will not be at the next try either
        if r.as_ref().is_err_and(is_missing_table) {
            note_refused();
        }
        ok(r, "AddCharacterCopper");
    }

    /// The purse row of `cid` changed by `change` (copper, silver, gold, platinum), once per `move_id`: the
    /// caller's transaction commits the id with the change. A column that would go below zero is paid out of
    /// the others, and a row that holds less than the whole is left empty.
    pub(crate) async fn change_purse(
        &self,
        c: &mut mysql_async::Conn,
        cid: u32,
        change: [i64; 4],
        move_id: u64,
    ) -> R<()> {
        use eq_db_repos::repo::query_affected;
        use mysql_async::prelude::Queryable;
        let new = query_affected(
            c,
            &format!(
                "INSERT IGNORE INTO {} (`key`, value, expires) \
                 VALUES ('rust-coin-{move_id}', '1', UNIX_TIMESTAMP() + 604800)",
                self.t("data_buckets")
            ),
        )
        .await?;
        if new == 0 {
            return Ok(());
        }
        let table = self.t("character_currency");
        let row: Option<(i64, i64, i64, i64)> = c
            .query_first(format!(
                "SELECT copper, silver, gold, platinum FROM {table} WHERE id = {cid} FOR UPDATE"
            ))
            .await?;
        let row = row.unwrap_or_default();
        let mut new: [i64; 4] = [row.0, row.1, row.2, row.3];
        for (v, d) in new.iter_mut().zip(change) {
            *v += d;
        }
        if new.iter().any(|v| *v < 0) {
            let all = (new[0] + 10 * new[1] + 100 * new[2] + 1000 * new[3]).max(0);
            new = [all % 10, all / 10 % 10, all / 100 % 10, all / 1000];
        }
        let [copper, silver, gold, platinum] = new;
        query_affected(
            c,
            &format!(
                "INSERT INTO {table} (id, copper, silver, gold, platinum) \
                 VALUES ({cid}, {copper}, {silver}, {gold}, {platinum}) ON DUPLICATE KEY UPDATE \
                 copper = {copper}, silver = {silver}, gold = {gold}, platinum = {platinum}"
            ),
        )
        .await
        .map(|_| ())
    }

    /// ZoneDatabase::SaveCharacterBinds: the set binds renumbered 0.. (kept C++ behavior).
    pub async fn save_character_binds(&self, cid: u32, pp: &PlayerProfile_Struct) {
        let v: Vec<CharacterBind> = pp
            .binds
            .iter()
            .filter(|b| b.zone_id != 0)
            .enumerate()
            .map(|(slot, b)| CharacterBind {
                id: cid,
                slot: slot as i32,
                zone_id: b.zone_id as u16,
                instance_id: b.instance_id,
                x: b.x,
                y: b.y,
                z: b.z,
                heading: b.heading,
            })
            .collect();
        if v.is_empty() {
            return;
        }
        let r: R<u64> = async {
            let mut c = self.conn().await?;
            self.rp::<CharacterBind>().replace_many(&mut c, &v).await
        }
        .await;
        ok(r, "SaveCharacterBinds");
    }

    /// ZoneDatabase::SaveCharacterTribute: the chosen tributes replace the rows
    pub async fn save_character_tribute(&self, cid: u32, pp: &PlayerProfile_Struct) {
        let v: Vec<CharacterTribute> = pp
            .tributes
            .iter()
            .filter(|t| t.tribute != u32::MAX)
            .map(|t| CharacterTribute {
                character_id: cid,
                tier: t.tier as u8,
                tribute: t.tribute,
                ..Default::default()
            })
            .collect();
        let r: R<u64> = async {
            let mut c = self.conn().await?;
            let repo = self.rp::<CharacterTribute>();
            // one transaction: a crash between the two must not leave the character without rows
            // (READ COMMITTED: see save_buff_rows)
            let mut opts = mysql_async::TxOpts::default();
            opts.with_isolation_level(mysql_async::IsolationLevel::ReadCommitted);
            let mut tx = c.start_transaction(opts).await?;
            repo.delete_where(&mut tx, &format!("character_id = {cid}"))
                .await?;
            if !v.is_empty() {
                repo.insert_many(&mut tx, &v).await?;
            }
            tx.commit().await?;
            Ok(0)
        }
        .await;
        ok(r, "SaveCharacterTribute");
    }

    /// Buffs::Save's rows: the character's rows replaced by `rows` in one transaction. The delete by character id
    /// takes gap locks under REPEATABLE READ (the default), and the inserts of the next character's save wait
    /// for them and the other way round: two saves at once deadlocked (the soak: `SaveBuffs ... Deadlock found`,
    /// the job runs again). Under READ COMMITTED a scan locks only the rows it deletes, so the saves of different
    /// characters never wait for each other. The rows left are the same.
    pub async fn save_buff_rows(
        &self,
        cid: u32,
        rows: &[eq_db_repos::tables::character_buffs::CharacterBuffs],
        isolation: Option<mysql_async::IsolationLevel>,
    ) -> R<()> {
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let mut conn = self.conn().await?;
        let mut opts = mysql_async::TxOpts::default();
        opts.with_isolation_level(isolation);
        let mut tx = conn.start_transaction(opts).await?;
        let repo = self.repo::<CharacterBuffs>();
        repo.delete_where(&mut tx, &format!("character_id = {cid}"))
            .await?;
        if !rows.is_empty() {
            repo.replace_many(&mut tx, rows).await?;
        }
        tx.commit().await
    }

    /// Whether the character (`account`: any character of its account) has entered a zone after `at` (unix
    /// seconds). `last_login` says so: a zone writes it at every CompleteConnect and with every full save,
    /// each with the time the write was queued.
    pub async fn entered_a_zone_since(
        &self,
        c: &mut mysql_async::Conn,
        cid: u32,
        at: i64,
        account: bool,
    ) -> R<bool> {
        let t = self.t("character_data");
        let whose = if account {
            format!("`account_id` = (SELECT `account_id` FROM `{t}` WHERE `id` = {cid})")
        } else {
            format!("`id` = {cid}")
        };
        let n: Option<u32> = mysql_async::prelude::Queryable::query_first(
            c,
            format!("SELECT COUNT(*) FROM `{t}` WHERE {whose} AND `last_login` > {at}"),
        )
        .await?;
        Ok(n.unwrap_or(0) > 0)
    }

    pub async fn set_last_login(&self, cid: u32, at: u32) {
        let t = self.t("character_data");
        self.raw(&format!(
            "UPDATE `{t}` SET `last_login` = {at} WHERE `id` = {cid}"
        ))
        .await;
    }

    /// BuyerRepository::DeleteBuyer: the buyer row of `cid`, its buy lines and their items
    pub async fn delete_buyer(&self, cid: u32) {
        let r = async {
            let mut c = self.conn().await?;
            self.delete_buyer_on(&mut c, cid).await
        }
        .await;
        crate::db::ok(r, "DeleteBuyer");
    }

    async fn delete_buyer_on(&self, c: &mut mysql_async::Conn, cid: u32) -> R<bool> {
        self.repo::<eq_db_repos::tables::buyer::Buyer>()
            .delete_buyer(
                c,
                cid,
                &self.t("buyer_buy_lines"),
                &self.t("buyer_trade_items"),
            )
            .await
    }

    /// CompleteConnect's first-login / last_login update of character_data; `at` is when it was queued. A
    /// first login deletes the trader and buyer rows first and writes first_login last, as the C++ does, so
    /// a failed delete is tried again.
    pub async fn update_login_times(&self, cid: u32, at: u32) {
        let r: R<()> = async {
            let mut c = self.conn().await?;
            let repo = self.rp::<CharacterData>();
            let mut e = repo.find_one(&mut c, cid).await?;
            if e.first_login == 0 {
                // TraderRepository::DeleteWhere(char_id), BuyerRepository::DeleteBuyer
                let trader = format!(
                    "DELETE FROM `{}` WHERE `char_id` = '{cid}'",
                    self.t("trader")
                );
                eq_db_repos::repo::query_raw(&mut c, &trader).await?;
                self.delete_buyer_on(&mut c, cid).await?;
                e.first_login = at;
            }
            e.last_login = at;
            let n = repo.update_one(&mut c, &e).await?;
            if n == 0 {
                log!(
                    Error,
                    "Failed to update login time for character_id [{cid}]"
                );
            }
            Ok(())
        }
        .await;
        ok(r, "CompleteConnect login times")
    }
}

/// Deletes the id of a coin move off the job: an attempt cut while it waits for the delete's reply
/// would run again and, the id gone, change the shared platinum twice.
pub(crate) fn forget_later(mut c: mysql_async::Conn, sql: String) {
    tokio::spawn(async move {
        let _ = eq_db_repos::repo::query_affected(&mut c, &sql).await;
    });
}

#[cfg(test)]
mod buff_save_tests {
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    use mysql_async::prelude::Queryable;

    /// Several characters save their buffs at once, over and over: with READ COMMITTED none of the saves fails
    /// with a deadlock, and the rows left are the last save's. (The same loop under the default isolation level
    /// is run first and its failures are printed: they are what the soak saw.)
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn characters_saving_buffs_at_once_do_not_deadlock() {
        crate::itest::with_scratch(&[("character_buffs", "")], |db| async move {
            let rows = |cid: u32, n: u8| -> Vec<CharacterBuffs> {
                (0..n)
                    .map(|s| CharacterBuffs {
                        character_id: cid,
                        slot_id: s,
                        spell_id: 100 + u16::from(s),
                        ..Default::default()
                    })
                    .collect()
            };
            let run = |iso: Option<mysql_async::IsolationLevel>| {
                let db = db.clone();
                async move {
                    let mut tasks = vec![];
                    for cid in [900_001u32, 900_002, 900_003, 900_004] {
                        let db = db.clone();
                        tasks.push(tokio::spawn(async move {
                            let mut failed = 0u32;
                            for i in 0..200u32 {
                                let r = rows(cid, (i % 7) as u8);
                                if db.save_buff_rows(cid, &r, iso).await.is_err() {
                                    failed += 1;
                                }
                            }
                            failed
                        }));
                    }
                    let mut failed = 0;
                    for t in tasks {
                        failed += t.await.unwrap();
                    }
                    failed
                }
            };
            let default_level = run(None).await;
            eprintln!("saves that failed under the default isolation level: {default_level} of 800");
            let read_committed = run(Some(mysql_async::IsolationLevel::ReadCommitted)).await;
            assert_eq!(read_committed, 0, "no deadlock under READ COMMITTED");
            // the last save of each character (199 % 7 = 3 rows) is what is left
            let mut c = db.conn().await.unwrap();
            let left: Vec<(u32, u64)> = c
                .query(format!(
                    "SELECT character_id, COUNT(*) FROM {} GROUP BY character_id ORDER BY character_id",
                    db.t("character_buffs")
                ))
                .await
                .unwrap();
            assert_eq!(
                left,
                vec![(900_001, 3), (900_002, 3), (900_003, 3), (900_004, 3)]
            );
        })
        .await;
    }
}

#[cfg(test)]
mod shared_platinum_tests {
    use mysql_async::prelude::Queryable;

    /// A coin move into the shared bank changes the purse row and the account's `sharedplat` together: when
    /// the purse write fails the account keeps its platinum (before, the account was already changed).
    #[tokio::test]
    async fn the_purse_and_the_shared_platinum_change_together_or_not_at_all() {
        const P: crate::itest::Scratch = crate::itest::Scratch("zz_rustitems_");
        crate::itest::with_scratch_at(
            P,
            &[
                ("account", ""),
                ("character_currency", ""),
                ("data_buckets", ""),
            ],
            |db| async move {
                let (acct, cur) = (format!("{P}account"), format!("{P}character_currency"));
                let mut c = db.conn().await.unwrap();
                c.query_drop(format!(
                    "INSERT INTO {acct} (id, name, sharedplat) VALUES (5, 'zzsp', 100)"
                ))
                .await
                .unwrap();
                let mut pp: crate::structs::emu::PlayerProfile_Struct = crate::pod::zeroed();
                pp.platinum = 7;
                db.save_character_currency_and_shared_platinum(9, &mut pp, 5, 40, 1)
                    .await;
                let got: Vec<(u32, u32)> = c
                    .query(format!(
                        "SELECT a.sharedplat, c.platinum FROM {acct} a, {cur} c WHERE a.id = 5 AND c.id = 9"
                    ))
                    .await
                    .unwrap();
                assert_eq!(got, vec![(140, 7)]);
                c.query_drop(format!(
                    "CREATE TRIGGER {cur}_fail BEFORE INSERT ON {cur} FOR EACH ROW \
                     SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'boom'"
                ))
                .await
                .unwrap();
                pp.platinum = 1;
                db.save_character_currency_and_shared_platinum(10, &mut pp, 5, -60, 2)
                    .await;
                let (sp, n): (u32, u32) = c
                    .query_first(format!(
                        "SELECT (SELECT sharedplat FROM {acct} WHERE id = 5), (SELECT COUNT(*) FROM {cur})"
                    ))
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!((sp, n), (140, 1));
            },
        )
        .await;
    }

    /// The id of the move is held by another transaction until the lock wait gives up: the connection
    /// goes back to the pool without an open transaction, or every later save on it would vanish.
    #[tokio::test]
    async fn a_coin_move_that_gives_up_on_a_lock_leaves_no_transaction_open() {
        const P: crate::itest::Scratch = crate::itest::Scratch("zz_rustitems_");
        let tables: &[(&str, &str)] = &[
            ("account", ""),
            ("character_currency", ""),
            ("data_buckets", ""),
        ];
        crate::itest::with_scratch_at(P, tables, |db| async move {
            let one = crate::itest::pool_of_one(&db);
            one.raw("SET SESSION innodb_lock_wait_timeout = 1").await;
            let mut other = db.own_conn().await.unwrap();
            other.query_drop("START TRANSACTION").await.unwrap();
            other
                .query_drop(format!(
                    "INSERT INTO {P}data_buckets (`key`, value) VALUES ('rust-coin-3', '')"
                ))
                .await
                .unwrap();
            let mut pp: crate::structs::emu::PlayerProfile_Struct = crate::pod::zeroed();
            one.save_character_currency_and_shared_platinum(9, &mut pp, 5, 40, 3)
                .await;
            pp.platinum = 7;
            one.save_character_currency(9, &mut pp).await;
            other.query_drop("ROLLBACK").await.unwrap();
            let plat: Option<u32> = other
                .query_first(format!(
                    "SELECT platinum FROM {P}character_currency WHERE id = 9"
                ))
                .await
                .unwrap();
            assert_eq!(plat, Some(7), "the later save is there for others to see");
        })
        .await;
    }

    /// Without `data_buckets` the move is not made, and is not taken as written.
    #[tokio::test]
    async fn a_coin_move_without_data_buckets_is_refused() {
        const P: crate::itest::Scratch = crate::itest::Scratch("zz_rustitems_");
        let tables: &[(&str, &str)] = &[("account", ""), ("character_currency", "")];
        crate::itest::with_scratch_at(P, tables, |db| async move {
            let fails = crate::db::WRITE_FAILS
                .scope(Default::default(), async {
                    let mut pp: crate::structs::emu::PlayerProfile_Struct = crate::pod::zeroed();
                    db.save_character_currency_and_shared_platinum(9, &mut pp, 5, 40, 3)
                        .await;
                    crate::db::WRITE_FAILS.with(|c| c.get())
                })
                .await;
            assert_eq!((fails.all, fails.refused), (1, 1));
        })
        .await;
    }

    /// The writer runs a job again when the reply to its COMMIT was lost: the shared platinum changes once.
    #[tokio::test]
    async fn a_coin_move_run_again_after_its_commit_changes_the_shared_platinum_once() {
        const P: crate::itest::Scratch = crate::itest::Scratch("zz_rustitems_");
        let tables: &[(&str, &str)] = &[
            ("account", ""),
            ("character_currency", ""),
            ("data_buckets", ""),
        ];
        crate::itest::with_scratch_at(P, tables, |db| async move {
            let acct = format!("{P}account");
            let mut c = db.conn().await.unwrap();
            c.query_drop(format!(
                "INSERT INTO {acct} (id, name, sharedplat) VALUES (5, 'zzsp', 100)"
            ))
            .await
            .unwrap();
            let (through, faults) = crate::itest::db_through_proxy(&db).await;
            let w = crate::writer::DbWriter::new(through);
            faults
                .lose_commit_reply
                .store(true, std::sync::atomic::Ordering::SeqCst);
            w.submit(9, move |db| async move {
                let mut pp: crate::structs::emu::PlayerProfile_Struct = crate::pod::zeroed();
                db.save_character_currency_and_shared_platinum(9, &mut pp, 5, 40, 77)
                    .await;
            })
            .await;
            w.hold_at(9, "test").await.unwrap();
            assert!(
                !faults
                    .lose_commit_reply
                    .load(std::sync::atomic::Ordering::SeqCst),
                "a reply was lost"
            );
            let sp: Option<u32> = c
                .query_first(format!("SELECT sharedplat FROM {acct} WHERE id = 5"))
                .await
                .unwrap();
            assert_eq!(sp, Some(140));
        })
        .await;
    }
}

#[cfg(test)]
mod login_row_tests {
    async fn cell(db: &crate::db::Db, col: &str) -> String {
        let t = db.t("character_data");
        let rows = db
            .raw(&format!("SELECT `{col}` FROM {t} WHERE id = 7"))
            .await;
        eq_db_repos::latin1_decode(rows[0][0].as_deref().unwrap_or_default())
    }

    async fn character(db: &crate::db::Db) {
        let t = db.t("character_data");
        db.raw(&format!(
            "INSERT INTO {t} (id, account_id, name) VALUES (7, 1, 'a')"
        ))
        .await;
    }

    /// `last_login` is what the late-save guard reads: a full save does not take it back, unless it is ahead of
    /// the clock (the clock stepped back).
    #[tokio::test]
    async fn a_full_save_keeps_the_later_last_login_unless_it_is_in_the_future() {
        crate::itest::with_scratch(&[("character_data", "")], |db| async move {
            character(&db).await;
            let mut pp: crate::structs::emu::PlayerProfile_Struct = crate::pod::zeroed();
            let epp = crate::pod::zeroed();
            let now = eq_db_repos::now() as u32;
            pp.lastlogin = now - 100;
            for (row, kept) in [(now - 10, now - 10), (now + 3600, now - 100)] {
                db.set_last_login(7, row).await;
                assert!(
                    db.save_character_data(7, 1, &pp, &epp, true, "", false)
                        .await
                );
                assert_eq!(cell(&db, "last_login").await, kept.to_string());
            }
        })
        .await;
    }

    #[tokio::test]
    async fn a_failed_trader_delete_is_tried_again_at_the_next_login() {
        let tables = [
            ("character_data", ""),
            ("trader", ""),
            ("buyer", ""),
            ("buyer_buy_lines", ""),
            ("buyer_trade_items", ""),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            character(&db).await;
            let t = db.t("trader");
            db.raw(&format!("INSERT INTO {t} (char_id) VALUES (7)"))
                .await;
            let rows = async || db.raw(&format!("SELECT char_id FROM {t}")).await.len();
            db.raw(&format!("RENAME TABLE {t} TO {t}_away")).await;
            db.update_login_times(7, 500).await;
            db.raw(&format!("RENAME TABLE {t}_away TO {t}")).await;
            assert_eq!(
                (cell(&db, "first_login").await.as_str(), rows().await),
                ("0", 1)
            );
            db.update_login_times(7, 600).await;
            assert_eq!(
                (cell(&db, "first_login").await.as_str(), rows().await),
                ("600", 0)
            );
        })
        .await;
    }
}
