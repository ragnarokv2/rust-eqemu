//! #set / #show sub commands main's files do not have (zone/gm_commands/set/*.cpp, show/*.cpp) - upstream
//! 1d9cb5c. On `run_sub` of gmcmd_cmds.rs, which tries `run_sub_gap` for a sub command no other handler
//! knows; each keeps the upstream usage text and answers.
//!
//! Under #show: aas, auto_login, client_version_summary, group_info, ip_lookup, petition, petition_info,
//! quest_errors, recipe, spells_list, traps, zone_data, zone_loot.
//!
//! Under #set: auto_login, class_permanent, date, gender_permanent, gm_status, loginserver_info, motd,
//! password, race_permanent, server_locked, time_zone.
//!
//! Saylinks are plain text (item links stay links), popup windows are the OP_OnLevelMessage of
//! `send_popup`.

use crate::Server;
use crate::gmcmd::{Sep, commify, to_bool, to_int};
use crate::gmcmd_cmds::Tgt;

/// ServerOP_IPLookup
const SERVER_OP_IP_LOOKUP: u16 = 0x002A;
/// ServerOP_ClientVersionSummary
const SERVER_OP_CLIENT_VERSION_SUMMARY: u16 = 0x0215;

/// ServerOP_Lock
const SERVER_OP_LOCK: u16 = 0x001B;
/// ServerOP_LSAccountUpdate
const SERVER_OP_LS_ACCOUNT_UPDATE: u16 = 0x100A;
/// ServerOP_SetWorldTime
const SERVER_OP_SET_WORLD_TIME: u16 = 0x200B;

/// DialogueWindow::TableCell
fn td(text: &str) -> String {
    format!("<td>{text}</td>")
}

/// DialogueWindow::TableRow of TableCells (an empty row is nothing, as upstream)
fn tr(cells: &[&str]) -> String {
    if cells.is_empty() {
        return String::new();
    }
    let body: String = cells.iter().map(|c| td(c)).collect();
    format!("<tr>{body}</tr>")
}

/// DialogueWindow::Table
fn table(rows: &str) -> String {
    if rows.is_empty() {
        return String::new();
    }
    format!("<table>{rows}</table>")
}

/// DialogueWindow::ColorMessage: the text in a named html colour (unknown names leave it plain)
fn color(name: &str, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    match crate::dialogue_tables::HTML_COLORS
        .iter()
        .find(|(n, _)| *n == name)
    {
        Some((_, hex)) => format!("<c \"{hex}\">{text}</c>"),
        None => text.to_string(),
    }
}

impl Server {
    /// The sub commands of this file (named by the C++ function, e.g. "SetHaste"). False = not one of them.
    pub(crate) async fn run_sub_gap(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "ShowGroupInfo" => self.sg_show_group_info(id),
            "ShowAAs" => self.sg_show_aas(id, sep),
            "ShowSpellsList" => self.sg_show_spells_list(id),
            "ShowTraps" => self.sg_show_traps(id),
            "ShowZoneLoot" => self.sg_show_zone_loot(id, sep),
            "ShowIPLookup" => self.sg_show_ip_lookup(id, sep),
            "ShowClientVersionSummary" => self.sg_show_client_version_summary(id),
            "ShowPetition" => self.sg_show_petition(id, sep, false).await,
            "ShowPetitionInfo" => self.sg_show_petition(id, sep, true).await,
            "ShowRecipe" => self.sg_show_recipe(id, sep).await,
            "ShowZoneData" => self.sg_show_zone_data(id),
            "ShowQuestErrors" => self.sg_show_quest_errors(id),
            "ShowAutoLogin" => self.sg_show_auto_login(id).await,
            "SetAutoLogin" => self.sg_set_auto_login(id, sep).await,
            "SetGMStatus" => self.sg_set_gm_status(id, sep).await,
            "SetMOTD" => self.sg_set_motd(id, sep),
            "SetServerLocked" => self.sg_set_server_locked(id, sep),
            "SetLoginserverInfo" => self.sg_set_loginserver_info(id, sep),
            "SetDate" => self.sg_set_date(id, sep),
            "SetTimeZone" => self.sg_set_time_zone(id, sep).await,
            "SetClassPermanent" => self.sg_set_class_permanent(id, sep).await,
            "SetRacePermanent" => self.sg_set_race_permanent(id, sep).await,
            "SetGenderPermanent" => self.sg_set_gender_permanent(id, sep).await,
            "SetPassword" => self.sg_set_password(id, sep).await,
            _ => return false,
        }
        true
    }

    /// SetGMStatus (gm_commands/set/set_gm_status.cpp): without arguments the status of the client
    /// target (else the caller) is read again from its account; with a status and an account name the
    /// account's status is set and the world server told (ServerOP_FlagUpdate). Kept from upstream:
    /// an account that already has the status counts as a failure (no row changes), and the account
    /// id of the update is looked up with an empty loginserver name.
    async fn sg_set_gm_status(&mut self, id: u16, sep: &Sep) {
        use eq_db_repos::tables::account::Account;
        if sep.argnum < 2 {
            let t = self.client_target(id);
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(id, &format!("Status level has been refreshed for {d}."));
            if t != id {
                let me = self.gm_name(Tgt::Client(id));
                self.gm_msg(t, &format!("Your status level has been refreshed by {me}."));
            }
            let account = self.entity.clients.get(&t).map_or(0, |c| c.account_id);
            self.world_flag_update(&account.to_le_bytes()).await;
            return;
        }
        if !sep.is_number(2) || sep.a(3).is_empty() {
            self.gm_msg(id, "Usage: #set gm_status [Status] [Account Name]");
            return;
        }
        let status = to_int(&sep.a(2)) as i32;
        if !(-2..=255).contains(&status) {
            self.gm_msg(
                id,
                "The lowest a status level can go is -2 and the highest a status level can go is 255.",
            );
            return;
        }
        let account_name = sep.plus(3);
        let admin = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        if status > i32::from(admin) {
            self.gm_msg(
                id,
                &format!(
                    "You cannot set someone's status level to {status} because your status level is only {admin}."
                ),
            );
            return;
        }
        // Database::SetAccountStatus, then GetAccountIDByName(account_name, "")
        let escaped = eq_db_repos::escape(&account_name);
        let mut updated = false;
        let mut account_id = 0u32;
        if let Ok(mut conn) = self.db.conn().await {
            let repo = self.db.repo::<Account>();
            let rows = crate::db::ok(
                repo.get_where(&mut conn, &format!("`name` = '{escaped}'"))
                    .await,
                "SetAccountStatus",
            );
            if let Some(mut e) = rows.into_iter().next() {
                e.status = status;
                updated =
                    crate::db::ok(repo.update_one(&mut conn, &e).await, "SetAccountStatus") > 0;
            }
            if updated && account_name.bytes().all(|b| b.is_ascii_alphanumeric()) {
                account_id = crate::db::ok(
                    repo.get_where(
                        &mut conn,
                        &format!("`name` = '{escaped}' AND `ls_id` = '' LIMIT 1"),
                    )
                    .await,
                    "GetAccountIDByName",
                )
                .first()
                .map_or(0, |e| e.id as u32);
            }
        }
        if !updated {
            self.gm_msg(
                id,
                &format!("Failed to set status level to {status} for account {account_name}."),
            );
            return;
        }
        self.gm_msg(
            id,
            &format!("Set GM status to {status} on account {account_name}."),
        );
        // ServerFlagUpdate_Struct {account_id u32, admin i16}
        let mut b = account_id.to_le_bytes().to_vec();
        b.extend((status as i16).to_le_bytes());
        self.world.send(crate::worldops::OP_FLAG_UPDATE, &b);
    }

    /// SetMOTD (gm_commands/set/set_motd.cpp): the new message of the day goes to the world server
    /// (ServerMotd_Struct: myname[64], motd[512]).
    fn sg_set_motd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set motd [Message]");
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (mut name, mut motd) = ([0i8; 64], [0i8; 512]);
        crate::pod::strn0cpy(&mut name, &c.name);
        crate::pod::strn0cpy(&mut motd, &eq_db_repos::latin1_encode(&sep.plus(2)));
        let b: Vec<u8> = name.iter().chain(motd.iter()).map(|&v| v as u8).collect();
        self.world.send(crate::servertalk::OP_SERVER_MOTD, &b);
    }

    /// SetServerLocked (gm_commands/set/set_server_locked.cpp): locks or unlocks the world server
    /// (ServerLock_Struct: character_name[64], is_locked). The world answers with an emote message.
    /// Not ported: the override by the old alias (#lock, #serverlock: locked whatever the argument;
    /// #unlock, #serverunlock: unlocked), which reads an entity variable the alias rewrite of
    /// `cmd_parent` does not set.
    fn sg_set_server_locked(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set server_locked [on|off]");
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut name = [0i8; 64];
        crate::pod::strn0cpy(&mut name, &c.name);
        let mut b: Vec<u8> = name.iter().map(|&v| v as u8).collect();
        b.push(u8::from(to_bool(&sep.a(2))));
        self.world.send(SERVER_OP_LOCK, &b);
    }

    /// SetLoginserverInfo (gm_commands/set/set_loginserver_info.cpp): the email and password of the
    /// caller's login server account go to the world server (LoginserverAccountUpdate, 249 bytes).
    fn sg_set_loginserver_info(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 {
            self.gm_msg(id, "Usage: #set lsinfo [Email] [Password]");
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        // world_account[31], world_password[31], user_account_id, user_account_name[31],
        // user_account_password[51], user_email[101]
        let mut b = vec![0u8; 249];
        b[62..66].copy_from_slice(&c.lsaccountid.to_le_bytes());
        // strn0cpy(dest, source, size): at most size - 1 bytes
        let mut put = |at: usize, size: usize, src: &[u8]| {
            let n = src.len().min(size - 1);
            b[at..at + n].copy_from_slice(&src[..n]);
        };
        put(66, 30, &c.account_name);
        put(97, 50, &eq_db_repos::latin1_encode(&sep.a(3)));
        put(148, 100, &eq_db_repos::latin1_encode(&sep.a(2)));
        self.world.send(SERVER_OP_LS_ACCOUNT_UPDATE, &b);
        self.gm_msg(
            id,
            "Your email and local loginserver password have been set.",
        );
    }

    /// SetDate (gm_commands/set/set_date.cpp, Zone::SetDate): the world's date goes to the world
    /// server (ServerOP_SetWorldTime), which sets it for every zone. As upstream, a given hour is
    /// stored (and shown) one higher.
    fn sg_set_date(&mut self, id: u16, sep: &Sep) {
        use crate::structs::emu::{TimeOfDay_Struct, eqTimeOfDay};
        if sep.argnum < 2 || !sep.is_number(2) || !sep.is_number(3) || !sep.is_number(4) {
            self.gm_msg(id, "Usage: #date [Year] [Month] [Day] [Hour] [Minute]");
            self.gm_msg(id, "Hour and Minute are optional");
            return;
        }
        let now = crate::unix_now();
        let (cur_hour, cur_minute) = self
            .zone
            .as_ref()
            .and_then(|z| z.zone_time.get_current_eq_time_of_day(now))
            .map_or((0, 0), |t| (t.hour, t.minute));
        let n = |i: usize| to_int(&sep.a(i)) as u32;
        let (year, month, day) = (n(2) as u16, n(3) as u8, n(4) as u8);
        let hour = if sep.is_number(5) {
            (n(5) + 1) as u8
        } else {
            cur_hour
        };
        let minute = if sep.is_number(6) {
            n(6) as u8
        } else {
            cur_minute
        };
        let text = format!(
            "Setting world time to {year}/{month}/{day} {}.",
            crate::gmcmd_cmds::zone_time_string(hour, minute)
        );
        self.gm_msg(id, &text);
        if self.world.connected() {
            let t = eqTimeOfDay {
                start_eqtime: TimeOfDay_Struct {
                    hour,
                    minute,
                    day,
                    month,
                    year: u32::from(year),
                },
                start_realtime: now,
            };
            self.world
                .send(SERVER_OP_SET_WORLD_TIME, crate::pod::bytes(&t));
        }
        let name = self.gm_name(Tgt::Client(id));
        crate::log!(Info, "{name} :: {text}");
    }

    /// SetTimeZone (gm_commands/set/set_time_zone.cpp): the time zone of the zone (minutes), saved in
    /// its `zone` row and sent to its clients as the new time of day. As upstream, the values are
    /// not clamped (its EQ::Clamp results are dropped).
    async fn sg_set_time_zone(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set time_zone [Hour] [Minute]");
            let tz = self.zone.as_ref().map_or(0, |z| z.zone_time.timezone);
            self.gm_msg(
                id,
                &format!(
                    "Current time zone is {}.",
                    crate::gmcmd_cmds::zone_time_string(
                        (tz / 60) as u32 as u8,
                        (tz % 60) as u32 as u8
                    )
                ),
            );
            return;
        }
        let hours = to_int(&sep.a(2)) as u32 as u8;
        let minutes = if sep.is_number(3) {
            to_int(&sep.a(3)) as u32 as u8
        } else {
            0
        };
        self.gm_msg(
            id,
            &format!(
                "Setting timezone to {}.",
                crate::gmcmd_cmds::zone_time_string(hours, minutes)
            ),
        );
        let new_timezone = i32::from(hours) * 60 + i32::from(minutes);
        let Some(z) = self.zone.as_mut() else { return };
        z.zone_time.timezone = new_timezone;
        let (zone_id, version) = (z.zone_id, z.instance_version);
        let tod = z.zone_time.get_current_eq_time_of_day(crate::unix_now());
        // ZoneRepository::SetTimeZone
        let _ = self
            .db
            .raw_ok(&format!(
                "UPDATE `{}` SET `timezone` = {new_timezone} WHERE `zoneidnumber` = {zone_id} AND `version` = {version}",
                self.db.t("zone")
            ))
            .await;
        if let Some(t) = tod {
            self.queue_clients_time_of_day(&t);
        }
    }

    /// SetClassPermanent (gm_commands/set/set_class_permanent.cpp): the class of the client target
    /// (else the caller) is changed and saved, and the client is kicked. This port saves the class
    /// of the mob (`fill_pp`), so it is set there as well as in the profile.
    async fn sg_set_class_permanent(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set class_permanent [Class ID]");
            return;
        }
        let t = self.client_target(id);
        let class_id = to_int(&sep.a(2)) as u32;
        let class_name = crate::names::class_name(class_id as u8);
        let d = self.target_desc(id, Tgt::Client(t), false);
        let me = self.gm_name(Tgt::Client(id));
        crate::log!(
            Info,
            "Class changed by {me} for {d} to {class_name} ({class_id})."
        );
        let Some(c) = self.cl(t) else { return };
        c.pp.class_ = class_id;
        c.class_ = class_id as u8;
        self.client_save(t, 0).await;
        if let Some(c) = self.cl(t) {
            c.kick("Class was changed.");
        }
        if t != id {
            self.gm_msg(
                id,
                &format!("Class changed for {d} to {class_name} ({class_id})."),
            );
        }
    }

    /// SetRacePermanent (gm_commands/set/set_race_permanent.cpp): the base race (and the gender that
    /// goes with it) of the client target (else the caller), saved and shown to everybody. This
    /// port saves the race and gender of the mob (`fill_pp`), so the illusion packet goes out before
    /// the save.
    async fn sg_set_race_permanent(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set race_permanent [Race ID]");
            self.gm_msg(
                id,
                "NOTE: Not all models are global. If a model is not global, it will appear as a Human on character select and in zones without the model.",
            );
            return;
        }
        let t = self.client_target(id);
        let race_id = to_int(&sep.a(2)) as u16;
        let Some(c) = self.cl(t) else { return };
        let gender_id = crate::default_gender::default_gender(race_id, c.pp.gender as u8);
        c.pp.race = u32::from(race_id);
        c.pp.gender = u32::from(gender_id);
        let size = c.size;
        let race_name = crate::names::race_name(race_id);
        let d = self.target_desc(id, Tgt::Client(t), false);
        let me = self.gm_name(Tgt::Client(id));
        crate::log!(
            Info,
            "Race changed by {me} for {d} to {race_name} ({race_id})"
        );
        self.send_illusion(
            t,
            &crate::illusion::Appearance {
                gender_id,
                race_id,
                size,
                ..Default::default()
            },
        );
        self.client_save(t, 0).await;
        self.gm_msg(
            id,
            &format!("Race changed for {d} to {race_name} ({race_id})."),
        );
    }

    /// SetGenderPermanent (gm_commands/set/set_gender_permanent.cpp): the base gender of the client
    /// target (else the caller), saved and shown to everybody (see `sg_set_race_permanent` for the
    /// order).
    async fn sg_set_gender_permanent(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Server| {
            s.gm_msg(id, "Usage: #set gender_permanent [Gender ID]");
            s.gm_msg(id, "Genders: 0 = Male, 1 = Female, 2 = Neuter");
        };
        if sep.argnum < 2 || !sep.is_number(2) {
            usage(self);
            return;
        }
        let t = self.client_target(id);
        let gender_id = to_int(&sep.a(2)) as u8;
        if gender_id > 2 {
            usage(self);
            return;
        }
        let gender_name = ["Male", "Female", "Neuter"][usize::from(gender_id)];
        let d = self.target_desc(id, Tgt::Client(t), false);
        let me = self.gm_name(Tgt::Client(id));
        crate::log!(
            Info,
            "Gender changed by {me} for {d} to {gender_name} ({gender_id})"
        );
        let Some(c) = self.cl(t) else { return };
        c.pp.gender = u32::from(gender_id);
        let (race_id, size) = (c.race, c.size);
        self.send_illusion(
            t,
            &crate::illusion::Appearance {
                gender_id,
                race_id,
                size,
                ..Default::default()
            },
        );
        self.client_save(t, 0).await;
        self.gm_msg(
            id,
            &format!("Gender changed for {d} to {gender_name} ({gender_id})."),
        );
    }

    /// SetPassword (gm_commands/set/set_password.cpp): the local password (MD5) of an account, by its
    /// name and loginserver ("eqemu" when not given). The password is escaped here (upstream puts it
    /// into the statement as typed).
    async fn sg_set_password(&mut self, id: u16, sep: &Sep) {
        use eq_db_repos::tables::account::Account;
        if sep.argnum < 3 {
            self.gm_msg(
                id,
                "Usage: #set password [Account Name] [Password] [Loginserver]",
            );
            return;
        }
        let (account_name, password) = (sep.a(2), sep.a(3));
        let loginserver = if sep.argnum >= 4 {
            sep.a(4)
        } else {
            "eqemu".to_string()
        };
        // Database::GetAccountIDByName: only for a name of letters and digits
        let mut account: Option<Account> = None;
        if account_name.bytes().all(|b| b.is_ascii_alphanumeric())
            && let Ok(mut conn) = self.db.conn().await
        {
            account = crate::db::ok(
                self.db
                    .repo::<Account>()
                    .get_where(
                        &mut conn,
                        &format!(
                            "`name` = '{}' AND `ls_id` = '{}' LIMIT 1",
                            eq_db_repos::escape(&account_name),
                            eq_db_repos::escape(&loginserver)
                        ),
                    )
                    .await,
                "GetAccountIDByName",
            )
            .into_iter()
            .next();
        }
        let Some(account) = account.filter(|a| a.id != 0) else {
            self.gm_msg(id, &format!("Account {account_name} was not found."));
            return;
        };
        let admin = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        if account.status as i16 > admin {
            self.gm_msg(
                id,
                &format!(
                    "You cannot change the password for Account {account_name} as its status is higher than yours."
                ),
            );
            return;
        }
        // AccountRepository::UpdatePassword
        let ok = self
            .db
            .raw_ok(&format!(
                "UPDATE `{}` SET `password` = MD5('{}') WHERE `id` = {}",
                self.db.t("account"),
                eq_db_repos::escape(&password),
                account.id
            ))
            .await
            .is_some();
        self.gm_msg(
            id,
            &format!(
                "Password {} changed for Account {account_name}.",
                if ok { "successfully" } else { "failed" }
            ),
        );
    }

    /// ShowIPLookup (gm_commands/show/show_ip_lookup.cpp): asks the world server for its client list,
    /// optionally only the entries of an IP address (ServerGenericWorldQuery_Struct: from[64], admin,
    /// then the query text).
    fn sg_show_ip_lookup(&mut self, id: u16, sep: &Sep) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut from = [0i8; 64];
        crate::pod::strn0cpy(&mut from, &c.name);
        let mut b: Vec<u8> = from.iter().map(|&v| v as u8).collect();
        b.extend(c.admin.to_le_bytes());
        b.extend(eq_db_repos::latin1_encode(&sep.plus(2)));
        self.world.send(SERVER_OP_IP_LOOKUP, &b);
    }

    /// ShowClientVersionSummary (gm_commands/show/show_client_version_summary.cpp): asks the world
    /// server for the client version counts (ServerRequestClientVersionSummary_Struct: Name[64]).
    fn sg_show_client_version_summary(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut name = [0i8; 64];
        crate::pod::strn0cpy(&mut name, &c.name);
        let b: Vec<u8> = name.iter().map(|&v| v as u8).collect();
        self.world.send(SERVER_OP_CLIENT_VERSION_SUMMARY, &b);
    }

    /// ShowPetition and ShowPetitionInfo (gm_commands/show/show_petition.cpp, show_petition_info.cpp):
    /// one petition by id, or the first 50 of the `petitions` table; `info` adds the account, zone,
    /// class, race and level.
    async fn sg_show_petition(&mut self, id: u16, sep: &Sep, info: bool) {
        use eq_db_repos::tables::petitions::Petitions;
        let line = |e: &Petitions| {
            let mut l = format!(
                "Petition {} | Name: {} Text: {}",
                e.petid, e.charname, e.petitiontext
            );
            if info {
                l += &format!(
                    " Account: {} Zone: {} Class: {} Race: {} Level: {}",
                    e.accountname,
                    e.zone,
                    crate::names::class_name(e.charclass as u8),
                    crate::names::race_name(e.charrace as u16),
                    e.charlevel
                );
            }
            l
        };
        let by_id = sep.is_number(2);
        let petition_id = to_int(&sep.a(2)) as u32;
        let list: Vec<Petitions> = match self.db.conn().await {
            Ok(mut conn) => {
                let repo = self.db.repo::<Petitions>();
                let rows = if by_id {
                    repo.get_where(&mut conn, &format!("petid = {petition_id}"))
                        .await
                } else {
                    repo.all(&mut conn).await
                };
                crate::db::ok(rows, "ShowPetition")
            }
            Err(_) => vec![],
        };
        if by_id {
            let m = match list.first() {
                Some(e) => line(e),
                None => format!("Petition ID {petition_id} was not found."),
            };
            self.gm_msg(id, &m);
            return;
        }
        let mut found = 0;
        for e in list.iter().take(50) {
            self.gm_msg(id, &line(e));
            found += 1;
        }
        if found == 50 {
            self.gm_msg(id, "50 Petitions found, max reached.");
        }
        self.gm_msg(
            id,
            &format!(
                "{found} Petition{} found.",
                if found != 1 { "s" } else { "" }
            ),
        );
    }

    /// ShowRecipe (gm_commands/show/show_recipe.cpp): the entries of a tradeskill recipe. The
    /// "Summon" saylink is the plain text of its command.
    async fn sg_show_recipe(&mut self, id: u16, sep: &Sep) {
        use eq_db_repos::tables::tradeskill_recipe::TradeskillRecipe;
        use eq_db_repos::tables::tradeskill_recipe_entries::TradeskillRecipeEntries;
        if !sep.is_number(2) {
            self.gm_msg(id, "Usage: #show recipe [Recipe ID]");
            return;
        }
        let recipe_id = to_int(&sep.a(2)) as u32;
        let (entries, recipe): (Vec<TradeskillRecipeEntries>, Vec<TradeskillRecipe>) =
            match self.db.conn().await {
                Ok(mut conn) => (
                    crate::db::ok(
                        self.db
                            .repo::<TradeskillRecipeEntries>()
                            .get_where(
                                &mut conn,
                                &format!("recipe_id = {recipe_id} ORDER BY id ASC"),
                            )
                            .await,
                        "ShowRecipe",
                    ),
                    crate::db::ok(
                        self.db
                            .repo::<TradeskillRecipe>()
                            .get_where(&mut conn, &format!("id = {recipe_id}"))
                            .await,
                        "ShowRecipe",
                    ),
                ),
                Err(_) => (vec![], vec![]),
            };
        let Some(r) = recipe.first().filter(|_| !entries.is_empty()) else {
            self.gm_msg(
                id,
                &format!("Recipe ID {recipe_id} has no entries or could not be found."),
            );
            return;
        };
        self.gm_msg(id, &format!("Recipe {recipe_id} | {}", r.name));
        let can_summon = self.gm_can(id, "summonitem");
        for (i, e) in entries.iter().enumerate() {
            let number = i + 1;
            let what = if e.item_id > 1000 {
                crate::inventory::item_link(self.get_item(e.item_id as u32).as_deref())
            } else {
                crate::gm_tables::OBJECT_TYPES
                    .iter()
                    .find(|(t, _)| *t == e.item_id as u32)
                    .map_or("UNKNOWN OBJECT TYPE", |(_, n)| n)
                    .to_string()
            };
            let summon = if can_summon && e.item_id > 1000 {
                format!(" | Summon (#si {})", e.item_id)
            } else {
                String::new()
            };
            self.gm_msg(
                id,
                &format!(
                    "Entry {number}{} | {what}{summon}",
                    if e.iscontainer > 0 {
                        " (Container)"
                    } else {
                        ""
                    }
                ),
            );
            let counts: Vec<String> = [
                ("Component", e.componentcount),
                ("Fail", e.failcount),
                ("Salvage", e.salvagecount),
                ("Success", e.successcount),
            ]
            .iter()
            .filter(|(_, n)| *n != 0)
            .map(|(label, n)| format!("{label}: {n}"))
            .collect();
            if !counts.is_empty() {
                self.gm_msg(
                    id,
                    &format!("Entry {number} Counts | {}", counts.join(" | ")),
                );
            }
        }
    }

    /// ShowZoneData (gm_commands/show/show_zone_data.cpp): the zone header (newzone_data) in a popup.
    /// The "%%" after the experience multiplier is what upstream sends (its popup text is not a
    /// printf format).
    fn sg_show_zone_data(&mut self, id: u16) {
        let Some(z) = self.zone.as_ref() else {
            return;
        };
        let nz = z.newzone_data;
        let (fog_red, fog_green, fog_blue) = (nz.fog_red, nz.fog_green, nz.fog_blue);
        let (fog_min, fog_max) = (nz.fog_minclip, nz.fog_maxclip);
        let mut rows = tr(&["Type", &nz.ztype.to_string()]);
        for i in 0..4 {
            rows += &tr(&[
                &format!("Fog {} Colors", i + 1),
                &format!(
                    "{} {} {}",
                    color("red_1", &fog_red[i].to_string()),
                    color("forest_green", &fog_green[i].to_string()),
                    color("royal_blue", &fog_blue[i].to_string())
                ),
            ]);
            rows += &tr(&[
                &format!("Fog {} Clipping", i + 1),
                &format!("{} to {}", fog_min[i], fog_max[i]),
            ]);
        }
        rows += &tr(&["Fog Density", &format!("{:.2}", { nz.fog_density })]);
        rows += &tr(&["Gravity", &format!("{:.2}", { nz.gravity })]);
        rows += &tr(&["Time Type", &nz.time_type.to_string()]);
        rows += &tr(&[
            "Experience Multiplier",
            &format!("{:.2}%%", { nz.zone_exp_multiplier } * 100.0),
        ]);
        rows += &tr(&[
            "Safe Coordinates",
            &format!(
                "{:.2}, {:.2}, {:.2} Heading: {:.2}",
                { nz.safe_x },
                { nz.safe_y },
                { nz.safe_z },
                { nz.safe_heading }
            ),
        ]);
        rows += &tr(&["Max Z", &format!("{:.2}", { nz.max_z })]);
        rows += &tr(&["Underworld Z", &format!("{:.2}", { nz.underworld })]);
        rows += &tr(&[
            "Clipping Distance",
            &format!("{} to {}", { nz.minclip }, { nz.maxclip }),
        ]);
        let (rain_chance, rain_duration) = (nz.rain_chance, nz.rain_duration);
        let (snow_chance, snow_duration) = (nz.snow_chance, nz.snow_duration);
        for i in 0..4 {
            if rain_chance[i] != 0 || rain_duration[i] != 0 {
                rows += &tr(&[
                    &format!("Rain {}", i + 1),
                    &format!("Chance: {}", rain_chance[i]),
                    &format!("Duration: {}", rain_duration[i]),
                ]);
            }
            if snow_chance[i] != 0 || snow_duration[i] != 0 {
                rows += &tr(&[
                    &format!("Snow {}", i + 1),
                    &format!("Chance: {}", snow_chance[i]),
                    &format!("Duration: {}", snow_duration[i]),
                ]);
            }
        }
        rows += &tr(&["Sky", &nz.sky.to_string()]);
        rows += &tr(&[
            "Suspend Buffs",
            &if nz.suspend_buffs != 0 {
                color("forest_green", "Y")
            } else {
                color("red_1", "N")
            },
        ]);
        for (label, v) in [
            ("Health Regen", nz.fast_regen_hp),
            ("Mana Regen", nz.fast_regen_mana),
            ("Endurance Regen", nz.fast_regen_endurance),
        ] {
            rows += &tr(&[
                label,
                &format!(
                    "{} ({})",
                    commify(i64::from(v)),
                    crate::strings::seconds_to_time(i64::from(v as i32))
                ),
            ]);
        }
        rows += &tr(&[
            "Maximum Aggro Distance",
            &commify(i64::from(nz.npc_aggro_max_dist)),
        ]);
        rows += &tr(&[
            "Underworld Teleport Index",
            &commify(i64::from(nz.underworld_teleport_index)),
        ]);
        rows += &tr(&[
            "Lava Damage",
            &format!(
                "{} to {}",
                commify(i64::from(nz.min_lava_damage)),
                commify(i64::from(nz.lava_damage))
            ),
        ]);
        let title = format!("Zone Data for {}", z.description());
        self.send_popup(id, &title, &table(&rows));
    }

    /// ShowQuestErrors (gm_commands/show/show_quest_errors.cpp): the script errors the quest parser
    /// has kept, at most World:MaximumQuestErrors of them. The list is asked from the script thread
    /// (the boot sweep's request with no NPC type to load).
    fn sg_show_quest_errors(&mut self, id: u16) {
        let errors = self
            .quests
            .as_ref()
            .map(|q| q.check_scripts(vec![]))
            .unwrap_or_default();
        if errors.is_empty() {
            self.gm_msg(id, "There are no Quest errors currently.");
            return;
        }
        self.gm_msg(id, "Quest errors currently are as follows:");
        let max = self.rules.i("World:MaximumQuestErrors");
        for (shown, e) in errors.iter().enumerate() {
            if shown as i64 >= i64::from(max) {
                self.gm_msg(
                    id,
                    &format!(
                        "Maximum of {max} error{} shown.",
                        if max != 1 { "s" } else { "" }
                    ),
                );
                break;
            }
            self.gm_msg(id, e);
        }
    }

    /// The `account` row of a client's account (AccountRepository::FindOne): id 0 when there is none.
    async fn sg_account(&mut self, account_id: u32) -> eq_db_repos::tables::account::Account {
        use eq_db_repos::tables::account::Account;
        self.writer.flush_all().await;
        match self.db.conn().await {
            Ok(mut conn) => self
                .db
                .repo::<Account>()
                .find_one(&mut conn, account_id as i32)
                .await
                .unwrap_or_default(),
            Err(_) => Account::default(),
        }
    }

    /// The target of the auto login commands: a GM's client target, else the caller.
    fn sg_auto_login_target(&self, id: u16) -> u16 {
        if self.entity.clients.get(&id).is_some_and(|c| c.get_gm()) {
            self.client_target(id)
        } else {
            id
        }
    }

    /// ShowAutoLogin (gm_commands/show/show_auto_login.cpp): the auto login character of the account
    /// (World:EnableAutoLogin).
    async fn sg_show_auto_login(&mut self, id: u16) {
        if !self.rules.b("World:EnableAutoLogin") {
            self.gm_msg(id, "Auto login is disabled.");
            return;
        }
        let t = self.sg_auto_login_target(id);
        let account_id = self.entity.clients.get(&t).map_or(0, |c| c.account_id);
        let e = self.sg_account(account_id).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        if e.id == 0 {
            self.gm_msg(id, &format!("Failed to find an account entry for {d}."));
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "Auto login character for {d} is set to '{}'.",
                e.auto_login_charname
            ),
        );
    }

    /// SetAutoLogin (gm_commands/set/set_auto_login.cpp): 1 makes the current character the auto
    /// login character of the account, 0 clears it (World:EnableAutoLogin).
    async fn sg_set_auto_login(&mut self, id: u16, sep: &Sep) {
        use eq_db_repos::tables::account::Account;
        if !self.rules.b("World:EnableAutoLogin") {
            self.gm_msg(id, "Auto login is disabled.");
            return;
        }
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set auto_login [0|1]");
            self.gm_msg(id, "0 = Disable auto login for your account");
            self.gm_msg(id, "1 = Set auto login character to your current character");
            return;
        }
        let t = self.sg_auto_login_target(id);
        let Some((account_id, name)) = self
            .entity
            .clients
            .get(&t)
            .map(|c| (c.account_id, eq_db_repos::latin1_decode(&c.name)))
        else {
            return;
        };
        let mut e = self.sg_account(account_id).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        if e.id == 0 {
            self.gm_msg(id, &format!("Failed to find an account entry for {d}."));
            return;
        }
        e.auto_login_charname = if to_bool(&sep.a(2)) {
            name
        } else {
            String::new()
        };
        if let Ok(mut conn) = self.db.conn().await {
            crate::db::ok(
                self.db.repo::<Account>().update_one(&mut conn, &e).await,
                "SetAutoLogin",
            );
        }
        self.gm_msg(
            id,
            &format!(
                "Auto login character has been set to '{}' for {d}.",
                e.auto_login_charname
            ),
        );
    }

    /// ShowAAs (gm_commands/show/show_aas.cpp, Client::ListPurchasedAAs): the purchased AAs of the
    /// client target (else the caller) by name with their rank, optionally only those whose name
    /// contains the search text.
    fn sg_show_aas(&mut self, id: u16, sep: &Sep) {
        use crate::aa::{Env, Subject};
        let t = self.client_target(id);
        let search = if sep.argnum >= 2 {
            sep.plus(2)
        } else {
            String::new()
        };
        let mut purchased: Vec<i32> = vec![];
        if let Some((data, rules, required)) = self.aa_parts(t)
            && let Some(c) = self.entity.clients.get(&t)
        {
            let env = Env {
                data: &data,
                rules,
                who: Subject::of(c),
                required_exp: required,
            };
            for a in data.abilities.values() {
                let mut rank = data.ranks.get(&a.first_rank_id);
                // a rank chain is never longer than the rank table
                let mut steps = 0;
                while let Some(r) = rank {
                    if !env.can_use(Some(r)) || steps > data.ranks.len() {
                        break;
                    }
                    if env.has_purchased(&c.aa, r) {
                        purchased.push(r.id);
                    }
                    rank = r.next.and_then(|n| data.ranks.get(&n));
                    steps += 1;
                }
            }
        }
        // std::map<std::string, uint8>: by name, the count is the rank
        let mut ranks: std::collections::BTreeMap<String, u8> = Default::default();
        let needle = search.to_lowercase();
        for rank_id in purchased {
            let name = self.aa_name(rank_id);
            if search.is_empty() || name.to_lowercase().contains(&needle) {
                let n = ranks.entry(name).or_insert(0);
                *n = n.wrapping_add(1);
            }
        }
        let you = self.target_desc(id, Tgt::Client(t), true);
        let have = if t == id { "have" } else { "has" };
        let matching = if search.is_empty() {
            String::new()
        } else {
            format!(" matching '{search}'")
        };
        if ranks.is_empty() {
            self.gm_msg(id, &format!("{you} {have} no purchased AAs{matching}."));
            return;
        }
        for (number, (name, rank)) in ranks.iter().enumerate() {
            self.gm_msg(id, &format!("{}. {name} (Rank {rank})", number + 1));
        }
        self.gm_msg(
            id,
            &format!(
                "{you} {have} {} purchased AA{}{matching}.",
                ranks.len(),
                if ranks.len() > 1 { "s" } else { "" }
            ),
        );
    }

    /// ShowSpellsList (gm_commands/show/show_spells_list.cpp, NPC::AISpellsList): the AI spells of the
    /// targeted NPC.
    fn sg_show_spells_list(&mut self, id: u16) {
        let Some(Tgt::Npc(n)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let name = self.gm_name(Tgt::Npc(n));
        let list = self
            .entity
            .npcs
            .get(&n)
            .and_then(|n| n.spell_ai.as_ref())
            .map(|ai| ai.spells.clone())
            .unwrap_or_default();
        if list.is_empty() {
            self.gm_msg(id, &format!("{name} has no AI spells."));
            return;
        }
        let mut lines = vec![format!("{name} has {} AI spells.", list.len())];
        for (i, s) in list.iter().enumerate() {
            let slot = i + 1;
            let spell_name = self.spells.get(s.spell_id).map_or_else(
                || "INVALID SPELL ID IN GETSPELLNAME".to_string(),
                |e| e.name.clone(),
            );
            lines.push(format!(
                "Spell {slot} | Name: {spell_name} ({}) Type: {} Mana Cost: {}",
                s.spell_id, s.kind, s.mana_cost
            ));
            lines.push(format!(
                "Spell {slot} | Priority: {} Recast Delay: {} Resist Difficulty: {}",
                s.priority, s.recast_delay, s.resist_adjust
            ));
            if s.time_cancast != 0 {
                lines.push(format!("Spell {slot} | Time Can Cast : {}", s.time_cancast));
            }
            if s.resist_adjust != 0 {
                lines.push(format!("Spell {slot} | Resist Adjust: {}", s.resist_adjust));
            }
            if s.min_hp != 0 || s.max_hp != 0 {
                lines.push(format!(
                    "Spell {slot} | Min HP: {} Max HP: {}",
                    s.min_hp, s.max_hp
                ));
            }
        }
        for l in lines {
            self.gm_msg(id, &l);
        }
    }

    /// ShowZoneLoot (gm_commands/show/show_zone_loot.cpp): the loot items of every NPC of the zone,
    /// or with an item id the NPCs that carry that item. The Goto and Show saylinks are plain text,
    /// and the NPCs come in entity id order (upstream walks an unordered map).
    fn sg_show_zone_loot(&mut self, id: u16, sep: &Sep) {
        let search = if sep.is_number(2) {
            to_int(&sep.a(2)) as u32
        } else {
            0
        };
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let mut lines = vec![];
        for (&nid, n) in &self.entity.npcs {
            let [x, y, z, _] = n.position;
            let goto = if instance_id != 0 {
                format!("#zoneinstance {instance_id} {x} {y} {z}")
            } else {
                format!("#zone {zone_id} {x} {y} {z}")
            };
            let npc_link = format!("{} (ID {nid}) | Goto ({goto})", self.gm_name(Tgt::Npc(nid)));
            for i in &n.loot_items {
                if search != 0 && i.item_id != search {
                    continue;
                }
                let number = lines.len() + 1;
                lines.push(if search != 0 {
                    format!("Item {number} | {npc_link}")
                } else {
                    let link = crate::inventory::item_link_loot(
                        self.get_item(i.item_id).as_deref(),
                        i.augs,
                    );
                    format!(
                        "Item {number} | {link} ({}) | {npc_link} | Show (#show zone_loot {})",
                        i.item_id, i.item_id
                    )
                });
            }
        }
        let count = lines.len();
        for l in lines {
            self.gm_msg(id, &l);
        }
        if search != 0 {
            let link = crate::inventory::item_link(self.get_item(search).as_deref());
            self.gm_msg(
                id,
                &format!(
                    "{link} ({search}) is dropping in {count} place{}.",
                    if count != 1 { "s" } else { "" }
                ),
            );
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "{count} Item{} {} dropping.",
                if count != 1 { "s" } else { "" },
                if count != 1 { "are" } else { "is" }
            ),
        );
    }

    /// ShowTraps (gm_commands/show/show_traps.cpp, EntityList::GetTrapInfo): every trap of the zone.
    fn sg_show_traps(&mut self, id: u16) {
        let mut lines = vec![];
        for (i, t) in self.traps.traps.iter().enumerate() {
            let number = i + 1;
            let is_set = t.chkarea_timer.enabled() && !t.reset_timer.enabled();
            lines.push(format!(
                "Trap {number} | ID: {} Active: {} Coordinates: {:.2}, {:.2}, {:.2}",
                t.trap_id,
                if is_set { "Yes" } else { "No" },
                t.pos[0],
                t.pos[1],
                t.pos[2]
            ));
            lines.push(format!(
                "Trap {number} | Times Triggered: {} Group: {}",
                t.times_triggered, t.group
            ));
            if !t.message.is_empty() {
                lines.push(format!("Trap {number} | Message: {}", t.message));
            }
        }
        let count = self.traps.traps.len();
        if count == 0 {
            self.gm_msg(id, "No traps were found.");
            return;
        }
        lines.push(format!(
            "{count} Trap{} found.",
            if count != 1 { "s" } else { "" }
        ));
        for l in lines {
            self.gm_msg(id, &l);
        }
    }

    /// GetTargetDescription(t, TargetDescriptionType::UCSelf)
    fn sg_desc_uc_self(&self, id: u16, t: Tgt) -> String {
        if t == Tgt::Client(id) {
            "Yourself".into()
        } else {
            self.target_desc(id, t, false)
        }
    }

    /// ShowGroupInfo (gm_commands/show/show_group_info.cpp): the group of the client target (else the
    /// caller) in a popup. The index is the place in this port's member list (the C++ shows the slot
    /// of its fixed array, which can have gaps).
    fn sg_show_group_info(&mut self, id: u16) {
        use crate::group_roles::Role;
        let t = self.client_target(id);
        let name_of = |s: &Server, i: u16| {
            s.entity
                .clients
                .get(&i)
                .map(|c| eq_db_repos::latin1_decode(&c.name))
                .unwrap_or_default()
        };
        let (t_name, my_name) = (name_of(self, t), name_of(self, id));
        let Some(g) = self.groups.get_group_by_client_name(&t_name) else {
            let d = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!("{d} {} not in a group.", if t == id { "are" } else { "is" }),
            );
            return;
        };
        let mut rows = tr(&["Group ID", &g.id.to_string()]);
        rows += &tr(&["Members", &g.count().to_string()]);
        rows += "<br><br>";
        rows += &tr(&["Index", "Name", "In Zone", "Assist", "Puller", "Tank"]);
        let yes = color("forest_green", "Y");
        let no = color("red_1", "N");
        let yn = |b: bool| if b { yes.as_str() } else { no.as_str() };
        for (i, m) in g.members.iter().enumerate() {
            if m.name.is_empty() {
                continue;
            }
            let shown = if m.name == my_name {
                format!("{} (You)", m.name)
            } else {
                m.name.clone()
            };
            let in_zone = self
                .entity
                .by_name(&eq_db_repos::latin1_encode(&m.name))
                .is_some();
            rows += &tr(&[
                &i.to_string(),
                &shown,
                yn(in_zone),
                yn(g.roles.has_role(&m.name, Role::Assist)),
                yn(g.roles.has_role(&m.name, Role::Puller)),
                yn(g.roles.has_role(&m.name, Role::Tank)),
            ]);
        }
        let d = self.sg_desc_uc_self(id, Tgt::Client(t));
        self.send_popup(id, &format!("Group Info for {d}"), &table(&rows));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;

    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};
    use crate::timer::Timer;

    /// A server (zone qeynos2 in its zone table, no database) and a connected client of that status.
    fn gm(status: i16) -> (Server, u16) {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let id = client(&mut s, "Admin", status);
        (s, id)
    }

    fn client(s: &mut Server, name: &str, status: i16) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.admin = status;
        s.entity.add_client(c)
    }

    fn zone(s: &mut Server) {
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
    }

    /// The text of the chat messages the client got (the other packets stay in its outbox).
    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let (mine, rest): (Vec<_>, Vec<_>) = c
            .outbox
            .drain(..)
            .partition(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg);
        c.outbox.extend(rest);
        mine.into_iter()
            .map(|(_, d)| {
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    /// The (title, text) of the popup windows the client got.
    fn popups(s: &mut Server, id: u16) -> Vec<(String, String)> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let (mine, rest): (Vec<_>, Vec<_>) = c
            .outbox
            .drain(..)
            .partition(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage);
        c.outbox.extend(rest);
        let text = |b: &[u8]| {
            String::from_utf8_lossy(b.split(|&c| c == 0).next().unwrap_or_default()).into_owned()
        };
        mine.into_iter()
            .map(|(_, d)| (text(&d[..128]), text(&d[128..128 + 4096])))
            .collect()
    }

    async fn run(s: &mut Server, id: u16, line: &str) -> Vec<String> {
        assert_eq!(s.command_dispatch(id, line.as_bytes(), false).await, 0);
        said(s, id)
    }

    /// The (opcode, data) of the packets sent to the world server, without the player events a GM
    /// command is logged with.
    fn world_sent(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) -> Vec<(u16, Vec<u8>)> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| (u16::from_le_bytes([f[9], f[10]]), f[11..].to_vec()))
            .filter(|(op, _)| *op != crate::servertalk::OP_PLAYER_EVENT)
            .collect()
    }

    fn name_at(d: &[u8], at: usize) -> String {
        String::from_utf8_lossy(d[at..].split(|&b| b == 0).next().unwrap_or_default()).into_owned()
    }

    fn spell(s: &mut Server, id: u16, name: &str) {
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), id);
        sp.name = name.into();
        s.spells.insert_for_test(sp);
    }

    fn npc(s: &mut Server) -> u16 {
        s.add_npc(crate::npc::Npc::new(
            Arc::new(crate::npc_types::NpcType::default()),
            0,
            [0.0; 4],
            None,
        ))
    }

    #[tokio::test(flavor = "current_thread")]
    async fn ip_lookup_and_version_summary_ask_the_world() {
        let (mut s, id) = gm(255);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        run(&mut s, id, "#show ip_lookup").await;
        run(&mut s, id, "#show ip_lookup 10.0.0.1").await;
        run(&mut s, id, "#show client_version_summary").await;
        let sent = world_sent(&mut rx);
        assert_eq!(sent.len(), 3, "{sent:?}");
        // ServerGenericWorldQuery_Struct: from, admin, then the query when there is one
        assert_eq!((sent[0].0, sent[0].1.len()), (0x002A, 66));
        assert_eq!(sent[0].1[64..66], 255i16.to_le_bytes());
        assert_eq!(sent[1].1.len(), 66 + 8);
        assert_eq!(name_at(&sent[1].1, 0), "Admin");
        assert_eq!(&sent[1].1[66..], b"10.0.0.1");
        assert_eq!((sent[2].0, sent[2].1.len()), (0x0215, 64));
        assert_eq!(name_at(&sent[2].1, 0), "Admin");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn zone_data_popup() {
        let (mut s, id) = gm(255);
        // no zone: nothing; with one: its header
        run(&mut s, id, "#show zone_data").await;
        assert!(popups(&mut s, id).is_empty());
        zone(&mut s);
        let z = s.zone.as_mut().unwrap();
        z.newzone_data.ztype = 1;
        z.newzone_data.fog_red[0] = 200;
        z.newzone_data.fog_minclip[0] = 450.0;
        z.newzone_data.fog_maxclip[0] = 500.5;
        z.newzone_data.gravity = 0.4;
        z.newzone_data.zone_exp_multiplier = 0.75;
        z.newzone_data.rain_chance[1] = 10;
        z.newzone_data.suspend_buffs = 1;
        z.newzone_data.fast_regen_hp = 180;
        z.newzone_data.npc_aggro_max_dist = 1200;
        run(&mut s, id, "#show zone_data").await;
        let p = popups(&mut s, id);
        assert!(p[0].0.starts_with("Zone Data for PID ("), "{p:?}");
        let t = &p[0].1;
        for part in [
            "<tr><td>Type</td><td>1</td></tr>",
            "<td>Fog 1 Colors</td><td><c \"#F62217\">200</c> <c \"#4E9258\">0</c> <c \"#2B60DE\">0</c></td>",
            "<td>Fog 1 Clipping</td><td>450 to 500.5</td>",
            "<td>Gravity</td><td>0.40</td>",
            "<td>Experience Multiplier</td><td>75.00%%</td>",
            "<tr><td>Rain 2</td><td>Chance: 10</td><td>Duration: 0</td></tr>",
            "<td>Suspend Buffs</td><td><c \"#4E9258\">Y</c></td>",
            "<td>Health Regen</td><td>180 (3 Minutes)</td>",
            "<td>Mana Regen</td><td>0 (Unknown)</td>",
            "<td>Maximum Aggro Distance</td><td>1,200</td>",
            "<td>Lava Damage</td><td>0 to 0</td>",
        ] {
            assert!(t.contains(part), "{part} not in {t}");
        }
        assert!(!t.contains("Rain 1") && !t.contains("Snow"), "{t}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn group_info_of_the_caller_or_the_client_target() {
        let (mut s, id) = gm(255);
        assert_eq!(
            run(&mut s, id, "#show group_info").await,
            ["You are not in a group."]
        );
        let other = client(&mut s, "Bob", 0);
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(other);
        // a group of Bob (leader, tank) and the caller
        let mut g = crate::groups::Group::new(44, "Bob".into());
        g.add_member("Bob".into(), 1, false);
        g.add_member("Admin".into(), 2, false);
        g.add_member("Away".into(), 3, false);
        g.roles.main_tank = "Bob".into();
        s.groups.groups.insert(44, g);
        run(&mut s, id, "#show group_info").await;
        let p = popups(&mut s, id);
        assert_eq!(p[0].0, format!("Group Info for Bob ({other})"));
        let (y, n) = ("<c \"#4E9258\">Y</c>", "<c \"#F62217\">N</c>");
        assert_eq!(
            p[0].1,
            format!(
                "<table><tr><td>Group ID</td><td>44</td></tr><tr><td>Members</td><td>3</td></tr><br><br>\
                 <tr><td>Index</td><td>Name</td><td>In Zone</td><td>Assist</td><td>Puller</td><td>Tank</td></tr>\
                 <tr><td>0</td><td>Bob</td><td>{y}</td><td>{n}</td><td>{n}</td><td>{y}</td></tr>\
                 <tr><td>1</td><td>Admin (You)</td><td>{y}</td><td>{n}</td><td>{n}</td><td>{n}</td></tr>\
                 <tr><td>2</td><td>Away</td><td>{n}</td><td>{n}</td><td>{n}</td><td>{n}</td></tr></table>"
            )
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn aas_and_the_ai_spells_of_an_npc() {
        let (mut s, id) = gm(255);
        assert_eq!(
            run(&mut s, id, "#show aas").await,
            ["You have no purchased AAs."]
        );
        assert_eq!(
            run(&mut s, id, "#show aas combat agility").await,
            ["You have no purchased AAs matching 'combat agility'."]
        );
        spell(&mut s, 1200, "Test Bolt");
        // #show spells_list
        assert_eq!(
            run(&mut s, id, "#show spells_list").await,
            ["You must target an NPC to use this command."]
        );
        let nid = npc(&mut s);
        s.entity.npcs.get_mut(&nid).unwrap().name = b"a_rat00".to_vec();
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(nid);
        assert_eq!(
            run(&mut s, id, "#show spells_list").await,
            ["a rat has no AI spells."]
        );
        let ai = |spell_id, min_hp| crate::npc_spells::AiSpell {
            spell_id,
            kind: 1,
            mana_cost: -1,
            recast_delay: 30,
            priority: 2,
            resist_adjust: -10,
            min_hp,
            max_hp: 0,
            time_cancast: 0,
        };
        s.entity.npcs.get_mut(&nid).unwrap().spell_ai = Some(Box::new(crate::npc_spells::NpcAi {
            spells: vec![ai(1200, 0), ai(9, 20)],
            vars: Default::default(),
            autocast: Timer::new(1000),
            mana_tic: Timer::new(6000),
        }));
        assert_eq!(
            run(&mut s, id, "#show spells_list").await,
            [
                "a rat has 2 AI spells.",
                "Spell 1 | Name: Test Bolt (1200) Type: 1 Mana Cost: -1",
                "Spell 1 | Priority: 2 Recast Delay: 30 Resist Difficulty: -10",
                "Spell 1 | Resist Adjust: -10",
                "Spell 2 | Name: INVALID SPELL ID IN GETSPELLNAME (9) Type: 1 Mana Cost: -1",
                "Spell 2 | Priority: 2 Recast Delay: 30 Resist Difficulty: -10",
                "Spell 2 | Resist Adjust: -10",
                "Spell 2 | Min HP: 20 Max HP: 0",
            ]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn traps_of_the_zone() {
        let (mut s, id) = gm(255);
        assert_eq!(
            run(&mut s, id, "#show traps").await,
            ["No traps were found."]
        );
        let mut reset = Timer::new(5000);
        reset.disable();
        s.traps.traps.push(crate::traps::Trap {
            trap_id: 31,
            db_id: 31,
            pos: [1.0, 2.5, -3.0],
            maxzdiff: 0.0,
            radius: 10.0,
            chance: 100,
            effect: 4,
            effectvalue: 10,
            effectvalue2: 20,
            skill: 0,
            level: 1,
            detected: false,
            disarmed: false,
            respawn_time: 60,
            respawn_var: 0,
            triggered_number: 0,
            times_triggered: 2,
            group: 1,
            despawn_when_triggered: false,
            charid: 0,
            undetectable: false,
            message: "Click!".into(),
            respawn_timer: Timer::disabled(),
            chkarea_timer: Timer::new(1000),
            reset_timer: reset,
            hidden_trigger: None,
        });
        assert_eq!(
            run(&mut s, id, "#show traps").await,
            [
                "Trap 1 | ID: 31 Active: Yes Coordinates: 1.00, 2.50, -3.00",
                "Trap 1 | Times Triggered: 2 Group: 1",
                "Trap 1 | Message: Click!",
                "1 Trap found.",
            ]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn petitions_recipe_and_quest_errors_without_rows() {
        let (mut s, id) = gm(255);
        assert_eq!(
            run(&mut s, id, "#show petition").await,
            ["0 Petitions found."]
        );
        assert_eq!(
            run(&mut s, id, "#show petition 12").await,
            ["Petition ID 12 was not found."]
        );
        assert_eq!(
            run(&mut s, id, "#show petition_info").await,
            ["0 Petitions found."]
        );
        assert_eq!(
            run(&mut s, id, "#show petition_info 3").await,
            ["Petition ID 3 was not found."]
        );
        assert_eq!(
            run(&mut s, id, "#show recipe").await,
            ["Usage: #show recipe [Recipe ID]"]
        );
        assert_eq!(
            run(&mut s, id, "#show recipe 50").await,
            ["Recipe ID 50 has no entries or could not be found."]
        );
        assert_eq!(
            run(&mut s, id, "#show quest_errors").await,
            ["There are no Quest errors currently."]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn auto_login_follows_the_rule_and_needs_the_account_row() {
        let (mut s, id) = gm(255);
        assert_eq!(
            run(&mut s, id, "#show auto_login").await,
            ["Auto login is disabled."]
        );
        assert_eq!(
            run(&mut s, id, "#set auto_login 1").await,
            ["Auto login is disabled."]
        );
        s.rules.set("World:EnableAutoLogin", "true");
        assert_eq!(
            run(&mut s, id, "#set auto_login").await,
            [
                "Usage: #set auto_login [0|1]",
                "0 = Disable auto login for your account",
                "1 = Set auto login character to your current character",
            ]
        );
        assert_eq!(
            run(&mut s, id, "#show auto_login").await,
            ["Failed to find an account entry for yourself."]
        );
        // a client target only counts for a GM
        let other = client(&mut s, "Bob", 0);
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(other);
        assert_eq!(
            run(&mut s, id, "#set auto_login 1").await,
            ["Failed to find an account entry for yourself."]
        );
        s.entity.clients.get_mut(&id).unwrap().pp.gm = 1;
        assert_eq!(
            run(&mut s, id, "#set auto_login 1").await,
            [format!(
                "Failed to find an account entry for Bob ({other})."
            )]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn gm_status_checks_and_the_world_packets_of_the_server_commands() {
        let (mut s, id) = gm(200);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        assert_eq!(
            run(&mut s, id, "#set gm_status 100").await,
            ["Usage: #set gm_status [Status] [Account Name]"]
        );
        assert_eq!(
            run(&mut s, id, "#set gm_status 300 someone").await,
            [
                "The lowest a status level can go is -2 and the highest a status level can go is 255."
            ]
        );
        assert_eq!(
            run(&mut s, id, "#set gm_status 250 someone").await,
            ["You cannot set someone's status level to 250 because your status level is only 200."]
        );
        assert_eq!(
            run(&mut s, id, "#set gm_status 100 some one").await,
            ["Failed to set status level to 100 for account some one."]
        );
        assert!(world_sent(&mut rx).is_empty());
        // motd, lock, loginserver info
        assert_eq!(
            run(&mut s, id, "#set motd").await,
            ["Usage: #set motd [Message]"]
        );
        run(&mut s, id, "#set motd Hello there, all").await;
        assert_eq!(
            run(&mut s, id, "#set server_locked").await,
            ["Usage: #set server_locked [on|off]"]
        );
        run(&mut s, id, "#set server_locked on").await;
        assert_eq!(
            run(&mut s, id, "#set loginserver_info me@example.com").await,
            ["Usage: #set lsinfo [Email] [Password]"]
        );
        run(&mut s, id, "#set loginserver_info me@example.com secret").await;
        let sent = world_sent(&mut rx);
        assert_eq!(sent.len(), 3, "{sent:?}");
        assert_eq!(sent[0].0, 0x001C);
        assert_eq!(name_at(&sent[0].1, 0), "Admin");
        assert_eq!(name_at(&sent[0].1, 64), "Hello there, all");
        assert_eq!((sent[1].0, sent[1].1.len()), (0x001B, 65));
        assert_eq!(name_at(&sent[1].1, 0), "Admin");
        assert_eq!(sent[1].1[64], 1);
        assert_eq!(sent[2].0, 0x100A);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn date_goes_to_the_world_and_the_time_zone_to_the_clients() {
        let (mut s, id) = gm(255);
        zone(&mut s);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        assert_eq!(
            run(&mut s, id, "#set date 3100 5").await,
            [
                "Usage: #date [Year] [Month] [Day] [Hour] [Minute]",
                "Hour and Minute are optional"
            ]
        );
        assert_eq!(
            run(&mut s, id, "#set date 3100 5 20 13 7").await,
            ["Setting world time to 3100/5/20 02:07 PM."]
        );
        let sent = world_sent(&mut rx);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0].0, 0x200B);
        // time zone
        let usage = run(&mut s, id, "#set time_zone").await;
        assert_eq!(usage[0], "Usage: #set time_zone [Hour] [Minute]");
        assert_eq!(
            run(&mut s, id, "#set time_zone 5 30").await,
            ["Setting timezone to 05:30 AM."]
        );
        assert_eq!(s.zone.as_ref().unwrap().zone_time.timezone, 330);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn permanent_class_race_and_gender() {
        let (mut s, id) = gm(255);
        assert_eq!(
            run(&mut s, id, "#set class_permanent").await,
            ["Usage: #set class_permanent [Class ID]"]
        );
        assert_eq!(run(&mut s, id, "#set race_permanent x").await.len(), 2);
        let usage = [
            "Usage: #set gender_permanent [Gender ID]",
            "Genders: 0 = Male, 1 = Female, 2 = Neuter",
        ];
        assert_eq!(run(&mut s, id, "#set gender_permanent").await, usage);
        assert_eq!(run(&mut s, id, "#set gender_permanent 3").await, usage);
        let other = client(&mut s, "Bob", 0);
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(other);
        assert_eq!(
            run(&mut s, id, "#set race_permanent 4").await,
            [format!("Race changed for Bob ({other}) to Wood Elf (4).")]
        );
        assert_eq!(
            run(&mut s, id, "#set gender_permanent 1").await,
            [format!("Gender changed for Bob ({other}) to Female (1).")]
        );
        assert_eq!(
            run(&mut s, id, "#set class_permanent 5").await,
            [format!(
                "Class changed for Bob ({other}) to Shadowknight (5)."
            )]
        );
        let c = &s.entity.clients[&other];
        assert_eq!((c.class_, { c.pp.class_ }), (5, 5));
        assert_eq!((c.race, { c.pp.race }), (4, 4));
        assert_eq!((c.gender, { c.pp.gender }), (1, 1));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn zone_loot_lists_the_items_the_npcs_carry() {
        let (mut s, id) = gm(255);
        zone(&mut s);
        assert_eq!(
            run(&mut s, id, "#show zone_loot").await,
            ["0 Items are dropping."]
        );
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1001;
        crate::pod::strn0cpy(&mut d.Name, b"Rusty Sword");
        let mut src = crate::item_data::DbItems::default();
        src.insert(d);
        s.items.source = Box::new(src);
        let nid = npc(&mut s);
        let n = s.entity.npcs.get_mut(&nid).unwrap();
        n.name = b"a_rat00".to_vec();
        n.position = [1.0, 2.5, -3.0, 0.0];
        let mut sword = crate::loot::LootItem::new(1001);
        sword.augs[0] = 55;
        n.loot_items = vec![sword, crate::loot::LootItem::new(7)];
        let npc_link = format!("a rat (ID {nid}) | Goto (#zone 2 1 2.5 -3)");
        assert_eq!(
            run(&mut s, id, "#show zone_loot").await,
            [
                format!(
                    "Item 1 | {} (1001) | {npc_link} | Show (#show zone_loot 1001)",
                    crate::inventory::item_link_loot(Some(&d), sword_augs())
                ),
                format!(
                    "Item 2 | {} (7) | {npc_link} | Show (#show zone_loot 7)",
                    crate::inventory::item_link(None)
                ),
                "2 Items are dropping.".to_string(),
            ]
        );
        assert_eq!(
            run(&mut s, id, "#show zone_loot 1001").await,
            [
                format!("Item 1 | {npc_link}"),
                format!(
                    "{} (1001) is dropping in 1 place.",
                    crate::inventory::item_link(Some(&d))
                ),
            ]
        );
        assert_eq!(
            run(&mut s, id, "#show zone_loot 9").await,
            [format!(
                "{} (9) is dropping in 0 places.",
                crate::inventory::item_link(None)
            )]
        );
        // the augments are part of the loot link
        assert_ne!(
            crate::inventory::item_link_loot(Some(&d), sword_augs()),
            crate::inventory::item_link(Some(&d))
        );
    }

    fn sword_augs() -> [u32; 6] {
        [55, 0, 0, 0, 0, 0]
    }

    #[tokio::test(flavor = "current_thread")]
    async fn password_needs_an_account() {
        let (mut s, id) = gm(255);
        assert_eq!(
            run(&mut s, id, "#set password someone").await,
            ["Usage: #set password [Account Name] [Password] [Loginserver]"]
        );
        assert_eq!(
            run(&mut s, id, "#set password someone secret").await,
            ["Account someone was not found."]
        );
    }
}
