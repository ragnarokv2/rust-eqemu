//! The commands of `zone/bot_commands/bot_bot.cpp` that make and unmake bots: `^create`, `^delete`,
//! `^camp`, `^list`, `^spawn`, `^stance`; with the checks they share (`Bot::CheckCampSpawnConditions`,
//! `CheckHighEnoughLevelForBots`, `CheckCreateLimit`, `CheckSpawnLimit`, `Client::GetBot*Limit`).

use eq_db_repos::tables::bot_data::BotData;
use eq_quest_lua::{BucketScope, DataCall};

use super::actionable::{AbType, abm};
use super::chat;
use super::db as bdb;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::{Sep, is_number, to_int};
use crate::names::{class_name, race_name};

/// `NO_BOT_LIMIT` (client_bot.cpp:20)
const NO_BOT_LIMIT: i32 = -1;

/// `GetGenderName`
pub fn gender_name(g: u32) -> &'static str {
    match g {
        0 => "Male",
        1 => "Female",
        2 => "Neuter",
        _ => "Unknown",
    }
}

/// `Stance::GetName` (common/emu_constants.h:739 `stance_names`)
pub fn stance_name(s: u8) -> &'static str {
    match s {
        1 => "Passive",
        2 => "Balanced",
        3 | 8 => "Efficient",
        4 => "Reactive",
        5 => "Aggressive",
        6 => "Assist",
        7 => "Burn",
        9 => "AE Burn",
        _ => "Unknown",
    }
}

/// `Bot::IsValidBotStance` (bot.cpp:13458)
pub fn is_valid_bot_stance(s: u8) -> bool {
    use crate::bot::stance::*;
    matches!(
        s,
        PASSIVE | BALANCED | EFFICIENT | AGGRESSIVE | ASSIST | BURN | AE_BURN
    )
}

/// `Bot::IsValidName(name)` (bot.cpp:1370): the name may be changed (first letter upper case).
pub fn is_valid_name(name: &mut String, allow_camel_case: bool) -> bool {
    if name.is_empty() {
        return false;
    }
    if name.as_bytes()[0].is_ascii_lowercase() {
        name.replace_range(..1, &name[..1].to_ascii_uppercase());
    }
    // `EQ::ValueWithin(name.size(), 4, 15)`
    if !(4..=15).contains(&name.len()) {
        return false;
    }
    if name.bytes().any(|c| c == b' ' || c == b'_') {
        return false;
    }
    if !allow_camel_case && name.bytes().skip(1).any(|c| c.is_ascii_uppercase()) {
        return false;
    }
    true
}

impl Server {
    /// `Client::GetBucket(name)` of the client's character
    async fn client_bucket(&self, id: u16, key: &str) -> String {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return String::new();
        };
        crate::data_bucket::run(
            &self.db,
            DataCall::BucketGet {
                scope: BucketScope {
                    character_id: cid,
                    ..Default::default()
                },
                key: key.to_string(),
            },
        )
        .await
        .unwrap_or_default()
    }

    /// `bot_creation_limit`, `bot_required_level` and `bot_spawn_limit` buckets, with `_<class>` for a class.
    async fn bot_bucket(&self, id: u16, base: &str, class_id: u8) -> String {
        let key = if class_id != 0 && (1..=16).contains(&class_id) {
            format!("{base}_{}", class_name(class_id).to_lowercase())
        } else {
            base.to_string()
        };
        self.client_bucket(id, &key).await
    }

    /// `Client::GetBotCreationLimit(class_id)` (client_bot.cpp:38); a uint32 (-1 is 4294967295).
    pub(crate) async fn bot_creation_limit(&self, id: u16, class_id: u8) -> u32 {
        let mut limit = self.rules.i("Bots:CreationLimit") as u32;
        let Some((gm, admin)) = self.entity.clients.get(&id).map(|c| (c.get_gm(), c.admin)) else {
            return limit;
        };
        if gm && i32::from(admin) >= self.rules.i("Bots:MinStatusToBypassCreateLimit") {
            return self.rules.i("Bots:MinStatusBypassCreateLimit") as u32;
        }
        let v = self.bot_bucket(id, "bot_creation_limit", class_id).await;
        if !v.is_empty() && is_number(&v) {
            limit = to_int(&v) as u32;
        }
        if class_id != 0 && v.is_empty() {
            limit = NO_BOT_LIMIT as u32;
        }
        limit
    }

    /// `Client::GetBotRequiredLevel(class_id)` (client_bot.cpp:65)
    pub(crate) async fn bot_required_level(&self, id: u16, class_id: u8) -> i32 {
        let mut level = self.rules.i("Bots:BotCharacterLevel");
        let Some((gm, admin)) = self.entity.clients.get(&id).map(|c| (c.get_gm(), c.admin)) else {
            return level;
        };
        if gm && i32::from(admin) >= self.rules.i("Bots:MinStatusToBypassBotLevelRequirement") {
            return 0;
        }
        let v = self.bot_bucket(id, "bot_required_level", class_id).await;
        if !v.is_empty() && is_number(&v) {
            level = to_int(&v) as i32;
        }
        if class_id != 0 && v.is_empty() {
            level = NO_BOT_LIMIT;
        }
        level
    }

    /// `Client::GetBotSpawnLimit(class_id)` (client_bot.cpp:92); -1 is no limit.
    pub(crate) async fn bot_spawn_limit(&self, id: u16, class_id: u8) -> i64 {
        let mut limit = i64::from(self.rules.i("Bots:SpawnLimit"));
        let Some((gm, admin, cid)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.get_gm(), c.admin, c.character_id))
        else {
            return limit;
        };
        if gm && i32::from(admin) >= self.rules.i("Bots:MinStatusToBypassSpawnLimit") {
            return i64::from(self.rules.i("Bots:MinStatusBypassSpawnLimit"));
        }
        let key_base = "bot_spawn_limit";
        let v = self.bot_bucket(id, key_base, class_id).await;
        if !v.is_empty() && is_number(&v) {
            limit = to_int(&v);
        }
        if class_id != 0 && v.is_empty() {
            return i64::from(NO_BOT_LIMIT);
        }
        if self.rules.b("Bots:QuestableSpawnLimit") {
            let name = if class_id != 0 && (1..=16).contains(&class_id) {
                format!("{key_base}_{}", class_name(class_id).to_lowercase())
            } else {
                key_base.to_string()
            };
            let rows = self
                .db
                .raw(&format!(
                    "SELECT `value` FROM `{}` WHERE `name` = '{}' AND `charid` = {cid} LIMIT 1",
                    self.db.t("quest_globals"),
                    name
                ))
                .await;
            if let Some(cell) = rows.first().and_then(|r| r.first()) {
                limit = to_int(&eq_db_repos::latin1_decode(
                    cell.as_deref().unwrap_or_default(),
                ));
            }
        }
        if class_id == 0 {
            let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
            let split = |s: &str| -> Vec<String> { s.split(',').map(str::to_string).collect() };
            let zones = split(self.rules.s("Bots:ZonesWithSpawnLimits"));
            if let Some(i) = zones.iter().position(|z| *z == zone_id.to_string()) {
                let limits = split(self.rules.s("Bots:ZoneSpawnLimits"));
                if zones.len() == limits.len() {
                    // std::stoul: a bad entry is logged and ignored
                    if let Ok(new) = limits[i].trim().parse::<u64>()
                        && (new as i64) < limit
                    {
                        limit = new as i64;
                    }
                }
            }
            let forced = split(self.rules.s("Bots:ZonesWithForcedSpawnLimits"));
            if let Some(i) = forced.iter().position(|z| *z == zone_id.to_string()) {
                let limits = split(self.rules.s("Bots:ZoneForcedSpawnLimits"));
                if forced.len() == limits.len()
                    && let Ok(new) = limits[i].trim().parse::<u64>()
                {
                    limit = new as i64;
                }
            }
        }
        limit
    }

    /// `Bot::CheckCampSpawnConditions` (bot.cpp:8723)
    pub(crate) fn bot_check_camp_spawn_conditions(&mut self, id: u16) -> bool {
        let engaged = |s: &Self, cid: u16| {
            s.entity
                .clients
                .get(&cid)
                .is_some_and(|c| !c.combat.hate.is_empty() || c.vitals.aggro_count > 0)
        };
        if self.rules.b("Bots:PreventBotSpawnOnFD") && self.is_feigned(id) {
            self.bot_msg(
                id,
                chat::WHITE,
                "You cannot camp or spawn bots while feigned.",
            );
            return false;
        }
        if self.rules.b("Bots:PreventBotSpawnOnEngaged") {
            let name = self
                .entity
                .clients
                .get(&id)
                .map(|c| String::from_utf8_lossy(&c.name).into_owned())
                .unwrap_or_default();
            if let Some(r) = self.raids.by_member(&name) {
                let members: Vec<String> = r.members.iter().map(|m| m.name.clone()).collect();
                let any = members.iter().any(|n| {
                    self.entity.clients.iter().any(|(&cid, c)| {
                        String::from_utf8_lossy(&c.name) == *n && engaged(self, cid)
                    })
                });
                if any {
                    self.bot_msg(
                        id,
                        chat::WHITE,
                        "You cannot camp or spawn bots while your raid is engaged.",
                    );
                    return false;
                }
            }
            if let Some(gid) = self.group_id_of_client(id) {
                let members = self.group_zone_clients(gid);
                if members.iter().any(|&m| engaged(self, m)) {
                    self.bot_msg(
                        id,
                        chat::WHITE,
                        "You cannot camp or spawn bots while your group is engaged,",
                    );
                    return false;
                }
            } else if engaged(self, id) {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    "You cannot camp or spawn bots while you are engaged,",
                );
                return false;
            }
        }
        true
    }

    /// `Bot::CheckHighEnoughLevelForBots(c, bot_class)` (bot.cpp:8763)
    pub(crate) async fn bot_check_level(&mut self, id: u16, class_id: u8) -> bool {
        let need = self.bot_required_level(id, class_id).await;
        let level = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| i32::from(c.level));
        if need >= 0 && level < need {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "You must be level {need} to spawn {}bots.",
                    if class_id != 0 {
                        class_name(class_id)
                    } else {
                        ""
                    }
                ),
            );
            return false;
        }
        true
    }

    /// `Bot::CheckCreateLimit(c, bot_count, bot_class)` (bot.cpp:8783)
    async fn bot_check_create_limit(&mut self, id: u16, count: u32, class_id: u8) -> bool {
        // the limit is a uint32: no limit is 4294967295, and `>= 0` is always true
        let limit = self.bot_creation_limit(id, class_id).await;
        if count >= limit {
            let cls = if class_id != 0 {
                class_name(class_id)
            } else {
                ""
            };
            let text = if limit != 0 {
                format!(
                    "You cannot create anymore than {limit} {cls}bot{}.",
                    if limit != 1 { "s" } else { "" }
                )
            } else {
                format!("You cannot create any {cls}bots.")
            };
            self.bot_msg(id, chat::YELLOW, &text);
            return false;
        }
        true
    }

    /// `Bot::CheckSpawnLimit(c, bot_class)` (bot.cpp:8826)
    async fn bot_check_spawn_limit(&mut self, id: u16, class_id: u8) -> bool {
        let limit = self.bot_spawn_limit(id, class_id).await;
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        // Bot::SpawnedBotCount(c->CharacterID(), bot_class)
        let spawned = i64::from(self.bot_spawned_count(cid, class_id));
        if limit >= 0 && spawned >= limit {
            let cls = if class_id != 0 {
                class_name(class_id)
            } else {
                ""
            };
            let text = if limit != 0 {
                format!(
                    "You cannot have more than {limit} spawned {cls}bot{}.",
                    if limit != 1 { "s" } else { "" }
                )
            } else {
                format!("You are not currently allowed to spawn any {cls}bots.")
            };
            self.bot_msg(id, chat::WHITE, &text);
            return false;
        }
        true
    }

    /// `Bot::IsValidRaceClassCombo(race, class)` (bot.cpp:1354)
    pub(crate) async fn bot_valid_race_class(&self, race: u16, class: u8) -> bool {
        let classes = bdb::race_class_bitmask(&self.db, race).await;
        classes & u32::from(crate::item_data::player_class_bit(u16::from(class))) != 0
    }

    /// `bot_command_clone` (bot_bot.cpp:92)
    pub(crate) async fn bot_command_clone(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_clone", &sep.a(0), "botclone") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Usage: <target_bot> {} [clone_name]", sep.a(0)),
            );
            return;
        }
        let Some(bot) = self.bot_as_target(id) else {
            self.bot_msg(
                id,
                chat::WHITE,
                "You must target a bot that you own to use this command!",
            );
            return;
        };
        let name = self.bot_name_of(bot);
        let bot_id = self.entity.npcs[&bot]
            .bot
            .as_deref()
            .map_or(0, |b| b.bot_id);
        if bot_id == 0 {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("An unknown error has occured with {name} (Bot ID {bot_id})."),
            );
            return;
        }
        if sep.a(1).is_empty() || sep.is_number(1) {
            self.bot_msg(id, chat::WHITE, "You must name your bot clone.");
            return;
        }
        let mut clone_name = sep.a(1);
        if !is_valid_name(&mut clone_name, self.rules.b("Bots:AllowCamelCaseNames")) {
            let camel = if self.rules.b("Bots:AllowCamelCaseNames") {
                "is"
            } else {
                "is not"
            };
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "'{clone_name}' is an invalid name. You may only use characters 'A-Z' or 'a-z' and it must be between 4 and 15 characters. Mixed case {camel} allowed."
                ),
            );
            return;
        }
        // BotDatabase::QueryNameAvailability
        let available = clone_name.len() <= 60
            && crate::titles::check_name_filter(&self.db, &clone_name, false).await
            && !self.is_name_used(&clone_name).await;
        if !available {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "The name '{clone_name}' is already being used or prohibited. Please choose a different name"
                ),
            );
            return;
        }
        let Some((owner_cid, class)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| c.character_id)
            .zip(self.entity.npcs.get(&bot).map(|n| n.class_))
        else {
            return;
        };
        let Some((count, class_count)) = bdb::bot_count(&self.db, owner_cid, class).await else {
            self.bot_msg(id, chat::YELLOW, "Failed to query bot count.");
            return;
        };
        if !self.bot_check_create_limit(id, count, 0).await
            || !self.bot_check_create_limit(id, class_count, class).await
        {
            return;
        }
        let Some(clone_id) = bdb::create_clone_bot(&self.db, bot_id, &clone_name).await else {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Failed to create clone bot '{clone_name}'."),
            );
            return;
        };
        let stance = match crate::bot::db::load_stance(&self.db, bot_id).await {
            Some(s) => s,
            None => {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("Failed to load stance from '{name}'."),
                );
                crate::bot::stance::PASSIVE
            }
        };
        if !crate::bot::db::save_stance(&self.db, clone_id, stance).await {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Failed to save stance for clone '{clone_name}'."),
            );
        }
        if !bdb::create_clone_bot_inventory(&self.db, bot_id, clone_id).await {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Failed to create clone bot inventory for clone '{clone_name}'."),
            );
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Bot Cloned | From: {name} To: {clone_name}"),
        );
    }

    /// `bot_command_create` (bot_bot.cpp:234)
    pub(crate) async fn bot_command_create(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_create", &sep.a(0), "botcreate") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_create_usage(id, &sep.a(0));
            return;
        }
        let args = sep.argnum;
        if args == 0 || sep.is_number(1) {
            self.bot_msg(id, chat::WHITE, "You must name your bot!");
            return;
        }
        let mut name = sep.a(1);
        // Strings::UcFirst
        if let Some(f) = name.chars().next().filter(char::is_ascii_lowercase) {
            name.replace_range(..1, &f.to_ascii_uppercase().to_string());
        }
        if args < 2 || !sep.is_number(2) {
            self.bot_msg(id, chat::WHITE, "Invalid class!");
            return;
        }
        let class = to_int(&sep.a(2)) as u8;
        if args < 3 || !sep.is_number(3) {
            self.bot_msg(id, chat::WHITE, "Invalid race!");
            return;
        }
        let race = to_int(&sep.a(3)) as u16;
        if args < 4 {
            self.bot_msg(id, chat::WHITE, "Invalid gender!");
            return;
        }
        let mut gender = 0u8;
        if sep.is_number(4) {
            gender = to_int(&sep.a(4)) as u8;
            if gender == 2 {
                gender = 0;
            }
        } else {
            let g = sep.a(4).to_ascii_lowercase();
            if g == "m" || g == "male" {
                gender = 0;
            } else if g == "f" || g == "female" {
                gender = 1;
            }
        }
        self.bot_create(id, name, class, race, gender).await;
    }

    /// The popup of `^create help` (bot_bot.cpp:253-340)
    fn bot_create_usage(&mut self, id: u16, arg0: &str) {
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Usage: {arg0} [Name] [Class] [Race] [Gender]"),
        );
        let list = |names: &[&str; 17], value: &dyn Fn(usize) -> u32| {
            let mut t = String::new();
            let (mut sep, mut count) = (" ", 0);
            for i in 0..=15 {
                t.push_str(sep);
                if count >= 4 {
                    t.push_str("<br>");
                    count = 0;
                }
                t.push_str(&format!("{} ({})", names[i + 1], value(i + 1)));
                count += 1;
                sep = ", ";
            }
            t
        };
        let mut w = String::from("Classes<br><c \"#FFFF\">");
        w.push_str(&list(&super::lists::CLASSES, &|i| i as u32));
        w.push_str("<br><br>");
        w.push_str("<c \"#FFFFFF\">Races<br><c \"#FFFF\">");
        w.push_str(&list(&super::lists::RACES, &|i| {
            u32::from(super::lists::RACE_VALUES[i])
        }));
        w.push_str("<br><br>");
        w.push_str("<c \"#FFFFFF\">Genders<br><c \"#FFFF\">");
        w.push_str(" Male (0), Female (1)");
        self.send_popup(id, "Bot Creation Options", &w);
    }

    /// `helper_bot_create` (bot_command.cpp:420): the bot id, 0 for none.
    pub(crate) async fn bot_create(
        &mut self,
        id: u16,
        mut name: String,
        class: u8,
        race: u16,
        gender: u8,
    ) -> u32 {
        if !is_valid_name(&mut name, self.rules.b("Bots:AllowCamelCaseNames")) {
            let camel = if self.rules.b("Bots:AllowCamelCaseNames") {
                "is"
            } else {
                "is not"
            };
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "'{name}' is an invalid name. You may only use characters 'A-Z' or 'a-z' and it must be between 4 and 15 characters with no spaces. Mixed case {camel} allowed."
                ),
            );
            return 0;
        }
        // BotDatabase::QueryNameAvailability
        let available = !name.is_empty()
            && name.len() <= 60
            && crate::titles::check_name_filter(&self.db, &name, false).await
            && !self.is_name_used(&name).await;
        if !available {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "The name '{name}' is already being used or prohibited. Please choose a different name"
                ),
            );
            return 0;
        }
        if !self.bot_valid_race_class(race, class).await {
            let (rn, cn) = (race_name(race), class_name(class));
            let link = crate::data_bucket::saylink_text(
                &self.db,
                &format!("^viewcombos {race}"),
                true,
                "view",
            )
            .await;
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "{rn} {cn} is an invalid race-class combination, would you like to {link} proper combinations for {rn}?"
                ),
            );
            return 0;
        }
        if gender > 1 {
            self.bot_msg(id, chat::WHITE, "Gender: Male (0) or Female (1)");
            return 0;
        }
        if !self.bot_check_level(id, 0).await || !self.bot_check_level(id, class).await {
            return 0;
        }
        let Some((owner_cid, level)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.character_id, c.level))
        else {
            return 0;
        };
        let Some((count, class_count)) = bdb::bot_count(&self.db, owner_cid, class).await else {
            self.bot_msg(id, chat::YELLOW, "Failed to query bot count.");
            return 0;
        };
        if !self.bot_check_create_limit(id, count, 0).await
            || !self.bot_check_create_limit(id, class_count, class).await
        {
            return 0;
        }
        let row = self.new_bot_row(owner_cid, &name, level, race, class, gender);
        let bot_id = bdb::insert_bot(&self.db, row).await;
        let Some(bot_id) = bot_id else {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Failed to create '{name}' due to unknown cause."),
            );
            return 0;
        };
        // Bot::Save of a new bot goes on with SaveStance (buffs, timers and settings: nothing to save yet)
        crate::bot::db::save_stance(
            &self.db,
            bot_id,
            crate::bot::BotState::default_stance(class),
        )
        .await;
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "Bot Created | Name: {name} ID: {bot_id} Race: {} Class: {}",
                race_name(race),
                class_name(class)
            ),
        );
        if self.quest_player_has_sub(crate::quest::Event::BotCreate) {
            let text = format!("{name} {bot_id} {race} {class} {gender}");
            self.quest_event_player(crate::quest::Event::BotCreate, id, &text);
        }
        self.bot_add_starting_items(bot_id, race, class).await;
        bot_id
    }

    /// `Bot::Bot(CreateDefaultNPCTypeStructForBot(..), owner)` (bot.cpp:25-137) then `BotDatabase::SaveNewBot`
    /// (bot_database.cpp:466): the row of a new bot, with the random look of `GenerateAppearance`.
    fn new_bot_row(
        &mut self,
        owner_cid: u32,
        name: &str,
        level: u8,
        race: u16,
        class: u8,
        gender: u8,
    ) -> BotData {
        let mut rnd = |a: i32, b: i32| self.zone.as_mut().map_or(a, |z| z.spawns.random.int(a, b));
        // Bot::GenerateAppearance (bot.cpp:1140)
        let drakkin = race == 522;
        let mut face = if race == 2 { rnd(0, 79) } else { rnd(0, 7) };
        let (hair, beard, beard_color);
        if drakkin {
            hair = rnd(0, 8);
            beard = rnd(0, 11);
            beard_color = rnd(0, 3);
        } else if gender != 0 {
            hair = rnd(0, 2);
            beard = 0;
            beard_color = 1;
            if race == 8 && rnd(1, 100) < 50 {
                face += 10;
            }
        } else {
            hair = rnd(0, 3);
            beard = rnd(0, 5);
            beard_color = rnd(0, 19);
        }
        let hair_color = if drakkin { rnd(0, 3) } else { rnd(0, 19) };
        let mut eye1 = rnd(0, 9);
        let eye2 = if drakkin {
            eye1 = rnd(0, 11);
            eye1
        } else if rnd(1, 100) > 96 {
            rnd(0, 9)
        } else {
            eye1
        };
        let (mut heritage, mut tattoo, mut details) = (0, 0, 0);
        if drakkin {
            heritage = rnd(0, 6);
            tattoo = rnd(0, 7);
            details = rnd(0, 7);
        }
        // Bot::GenerateBaseStats on the defaults of CreateDefaultNPCTypeStructForBot (AC 12, ATK 75, stats 75,
        // MR 25, FR 25, CR 25, PR 15, DR 15, Corruption 15): the class and race bonuses, the class's spell list
        // and the race's size
        let (st, spells_id, size) = crate::bot::base_stats::generate_base_stats(
            class,
            race,
            6.0,
            crate::bot::base_stats::Stats {
                str_: 75,
                sta: 75,
                dex: 75,
                agi: 75,
                wis: 75,
                int_: 75,
                cha: 75,
                atk: 75,
                mr: 25,
                fr: 25,
                dr: 15,
                pr: 15,
                cr: 25,
                corrup: 15,
            },
        );
        let now = crate::unix_now() as u32;
        let mut row = BotData {
            spells_id,
            owner_id: owner_cid,
            name: name.to_string(),
            gender: gender as i8,
            race: race as i16,
            class_: class as i8,
            level,
            creation_day: now,
            last_spawn: now,
            size,
            face,
            hair_color,
            hair_style: hair,
            beard,
            beard_color,
            eye_color_1: eye1,
            eye_color_2: eye2,
            drakkin_heritage: heritage,
            drakkin_tattoo: tattoo,
            drakkin_details: details,
            ac: 12,
            atk: st.atk,
            // set below from `GenerateBaseHitPoints` / `GenerateBaseManaPoints`
            hp: 0,
            mana: 0,
            str: st.str_,
            sta: st.sta,
            cha: st.cha,
            dex: st.dex,
            int_: st.int_,
            agi: st.agi,
            wis: st.wis,
            fire: st.fr as i16,
            cold: st.cr as i16,
            magic: st.mr as i16,
            poison: st.pr as i16,
            disease: st.dr as i16,
            corruption: st.corrup as i16,
            expansion_bitmask: self.rules.i("Bots:BotExpansionSettings"),
            ..Default::default()
        };
        // current_hp = GenerateBaseHitPoints(); current_mana = GenerateBaseManaPoints() (bot.cpp:124): the bot is
        // saved with them
        let lm = {
            let tmp = crate::bot::spawn::bot_from_data(&row, None);
            self.rules.f().class_level_factor(&tmp.as_formula_mob())
        };
        let sod = self.rules.b("Character:SoDClientUseSoDHPManaEnd");
        row.hp = i64::from(crate::bot::vitals::base_hp(
            i32::from(level),
            st.sta,
            class,
            lm,
            sod,
        ));
        row.mana = i64::from(crate::bot::vitals::base_mana(
            i32::from(level),
            class,
            st.int_,
            st.wis,
            sod,
        ));
        row
    }

    /// `bot_command_delete` (bot_bot.cpp:414)
    pub(crate) async fn bot_command_delete(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_delete", &sep.a(0), "botdelete") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("usage: <target_bot> {}", sep.a(0)),
            );
            return;
        }
        if !self.bot_check_camp_spawn_conditions(id) {
            return;
        }
        let Some(bot) = self.bot_as_target(id) else {
            self.bot_msg(
                id,
                chat::WHITE,
                "You must <target> a bot that you own to use this command",
            );
            return;
        };
        let name = self.bot_name_of(bot);
        // `delete_confirm.find("confirm") != npos`
        if !sep.a(1).contains("confirm") {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "You must type {} confirm to confirm the deletion of {name}.",
                    sep.a(0)
                ),
            );
            return;
        }
        let bot_id = self.entity.npcs[&bot]
            .bot
            .as_deref()
            .map_or(0, |b| b.bot_id);
        if !self.bot_delete_bot(bot).await {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Failed to delete '{name}' due to database error"),
            );
            return;
        }
        self.bot_camp(bot, false).await;
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Successfully deleted bot '{name}' (id: {bot_id})"),
        );
    }

    /// `Bot::DeleteBot`: the bot leaves its group and raid, its rows go and its pet is let go (the camp that follows
    /// is the caller's: `^botdelete` camps, `Lua_Bot::DeleteBot` does not). False when the database refuses.
    pub(crate) async fn bot_delete_bot(&mut self, bot: u16) -> bool {
        let name = self.bot_name_of(bot);
        let bot_id = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or(0, |b| b.bot_id);
        let bot_name = self.mob_latin1_name(bot).unwrap_or_default();
        if let Some(gid) = self
            .groups
            .get_group_by_client_name(&bot_name)
            .map(|g| g.id)
        {
            self.bot_remove_from_group(bot, gid).await;
        }
        if self.raid_id_of(&bot_name).is_some() {
            self.bot_remove_from_raid(bot).await;
        }
        if !bdb::delete_bot(&self.db, bot_id, &name, self.rules.b("Bots:BotSoftDeletes")).await {
            return false;
        }
        // Bot::DeletePet lets the pet go before the camp, which then finds none to depop
        self.bot_orphan_pet(bot);
        true
    }

    /// `bot_command_camp` (bot_bot.cpp:48)
    pub(crate) async fn bot_command_camp(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_camp", &sep.a(0), "botcamp") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "usage: {} ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))",
                    sep.a(0)
                ),
            );
            return;
        }
        if !self.bot_check_camp_spawn_conditions(id) {
            return;
        }
        let arg1 = sep.a(1);
        let class_race = arg1 == "byclass" || arg1 == "byrace";
        let arg2 = sep.a(2);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &arg1,
            abm::TYPE1,
            (!class_race).then_some(arg2.as_str()),
            if class_race { to_int(&arg2) as u16 } else { 0 },
        );
        if t == AbType::None {
            return;
        }
        for &b in &sbl {
            self.bot_camp(b, true).await;
        }
        if !sbl.is_empty() {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("{} of your bots have been camped.", sbl.len()),
            );
        }
    }

    /// `bot_command_list_bots` (bot_bot.cpp:690)
    pub(crate) async fn bot_command_list_bots(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_list", &sep.a(0), "botlist") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Usage: {} (account) ([class] [value]) ([race] [value]) ([name] [partial-full])",
                    sep.a(0)
                ),
            );
            self.bot_msg(
                id,
                chat::WHITE,
                "Note: Filter criteria is orderless and optional.",
            );
            return;
        }
        let mut by_account = false;
        let mut seps = 1;
        let (mut class_f, mut race_f, mut name_f): (Option<i64>, Option<i64>, Option<String>) =
            (None, None, None);
        if sep.a(1).eq_ignore_ascii_case("account") {
            by_account = true;
            seps = 2;
        }
        // FilterCount (3) * 2 = 6
        let mut i = seps;
        while i < 6 {
            let a = sep.a(i);
            if a.is_empty() {
                break;
            }
            if a.eq_ignore_ascii_case("class") {
                class_f = Some(to_int(&sep.a(i + 1)));
            } else if a.eq_ignore_ascii_case("race") {
                race_f = Some(to_int(&sep.a(i + 1)));
            } else if a.eq_ignore_ascii_case("name") {
                name_f = Some(sep.a(i + 1).to_lowercase());
            } else {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!(
                        "A numeric value or name is required to use the filter property of this command (f: '{a}', v: '{}')",
                        sep.a(i + 1)
                    ),
                );
                return;
            }
            i += 2;
        }
        let Some((cid, cname)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.character_id, eq_db_repos::latin1_decode(&c.name)))
        else {
            return;
        };
        let Some(list) = bdb::load_bots_list(&self.db, cid, &cname, by_account).await else {
            return;
        };
        if list.is_empty() {
            self.bot_msg(id, chat::WHITE, "You have no bots.");
            return;
        }
        let spawned: Vec<String> = self
            .entity
            .npcs
            .values()
            .filter(|n| n.bot.is_some() && !n.p_depop)
            .map(|n| eq_db_repos::latin1_decode(&n.name))
            .collect();
        let (mut shown, mut owned, mut number) = (0, 0, 1);
        for b in &list {
            if class_f.is_some_and(|c| c != i64::from(b.class_))
                || race_f.is_some_and(|r| r != i64::from(b.race))
                || name_f
                    .as_ref()
                    .is_some_and(|n| !b.name.to_lowercase().contains(n.as_str()))
            {
                continue;
            }
            let is_spawned = spawned.contains(&b.name);
            let shown_name = if cid == b.owner_id && !is_spawned {
                crate::data_bucket::saylink_text(
                    &self.db,
                    &format!("^spawn {}", b.name),
                    true,
                    &b.name,
                )
                .await
            } else {
                b.name.clone()
            };
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Bot {number} | {shown_name} is a Level {} {} {} {} owned by {}.",
                    b.level,
                    gender_name(u32::from(b.gender)),
                    race_name(b.race),
                    class_name(b.class_),
                    b.owner_name
                ),
            );
            if cid == b.owner_id {
                owned += 1;
            }
            shown += 1;
            number += 1;
        }
        if shown == 0 {
            self.bot_msg(id, chat::WHITE, "You have no bots meeting this criteria.");
            return;
        }
        let plural =
            |n: i32, one: &'static str, many: &'static str| if n != 1 { many } else { one };
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{shown} Of {} bot{} shown, {owned} {} owned by you.",
                list.len(),
                if shown != 1 { "s" } else { "" },
                plural(owned, "is", "are")
            ),
        );
        self.bot_msg(
            id,
            chat::WHITE,
            "Note: You can spawn any owned bots by clicking their name if they are not already spawned.",
        );
        self.bot_msg(id, chat::WHITE, "Your bot creation limits are as follows:");
        let overall = self.bot_creation_limit(id, 0).await;
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "Overall | {overall} Bot{}",
                if overall != 1 { "s" } else { "" }
            ),
        );
        for class_id in 1..=16u8 {
            let l = self.bot_creation_limit(id, class_id).await;
            if l != NO_BOT_LIMIT as u32 && l != overall {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!(
                        "{} | {l} Bot{}",
                        class_name(class_id),
                        if l != 1 { "s" } else { "" }
                    ),
                );
            }
        }
    }

    /// `bot_command_spawn` (bot_bot.cpp:911)
    pub(crate) async fn bot_command_spawn(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_spawn", &sep.a(0), "botspawn") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Usage: {} [bot_name] [optional: silent]", sep.a(0)),
            );
            return;
        }
        if !self.bot_check_level(id, 0).await
            || !self.bot_check_camp_spawn_conditions(id)
            || !self.bot_check_spawn_limit(id, 0).await
        {
            return;
        }
        if sep.a(1).is_empty() || sep.is_number(1) {
            self.bot_msg(
                id,
                chat::WHITE,
                "You must specify a name to use this command.",
            );
            return;
        }
        let name = sep.a(1);
        let Some((bot_id, class)) = bdb::load_bot_id(&self.db, &name).await else {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Failed to load bot ID for '{name}'."),
            );
            return;
        };
        if bot_id == 0 {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("You don't own a bot named '{name}'."),
            );
            return;
        }
        if !self.bot_check_level(id, class).await || !self.bot_check_spawn_limit(id, class).await {
            return;
        }
        // EntityList::GetMobByBotID
        if self
            .entity
            .npcs
            .values()
            .any(|n| !n.p_depop && n.bot.as_deref().is_some_and(|b| b.bot_id == bot_id))
        {
            self.bot_msg(id, chat::WHITE, &format!("'{name}' is already spawned."));
            return;
        }
        let Some(bot) = self.bot_load(bot_id).await else {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Invalid bot '{name}' (ID {bot_id})"),
            );
            return;
        };
        let Some(eid) = self.bot_spawn(bot, id).await else {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Failed to spawn '{name}' (ID {bot_id})"),
            );
            return;
        };
        const MESSAGES: [&str; 17] = [
            "I am ready to fight!",
            "A solid weapon is my ally!",
            "The pious shall never die!",
            "I am the symbol of Light!",
            "There are enemies near!",
            "Out of the shadows, I step!",
            "Nature's fury shall be wrought!",
            "Your punishment will be my fist!",
            "Music is the overture of battle! ",
            "Daggers into the backs of my enemies!",
            "More bones to grind!",
            "Death is only the beginning!",
            "I am the harbinger of demise!",
            "The elements are at my command!",
            "No being can resist my charm!",
            "Battles are won by hand and paw!",
            "My bloodthirst shall not be quenched!",
        ];
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let say = self.owner_option(cid, OPTION_SPAWN_MESSAGE_SAY).await;
        let tell = self.owner_option(cid, OPTION_SPAWN_MESSAGE_TELL).await;
        let class_specific = self
            .owner_option(cid, OPTION_SPAWN_MESSAGE_CLASS_SPECIFIC)
            .await;
        // VALIDATECLASSID: a class id out of 1..=16 is 0
        let class_now = self.entity.npcs[&eid].class_;
        let index = if class_specific && (1..=16).contains(&class_now) {
            usize::from(class_now)
        } else {
            0
        };
        let silent = sep.a(2) == "silent";
        if !silent && say {
            self.bot_raid_group_say(eid, MESSAGES[index]);
        } else if !silent && tell {
            self.bot_owner_message(eid, MESSAGES[index]);
        }
    }

    /// `Client::GetBotOption(boo)`: the defaults of `Client::Client` (client.cpp:360), then the owner's
    /// `bot_owner_options` rows (`BotDatabase::LoadOwnerOptions`, read when it is asked).
    pub(crate) async fn owner_option(&self, owner_cid: u32, option: u16) -> bool {
        if let Some(&v) = self.bot_commands.owner_opts.get(&(owner_cid, option)) {
            return v;
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT `option_value` FROM `{}` WHERE `owner_id` = {owner_cid} AND `option_type` = {option} LIMIT 1",
                self.db.t("bot_owner_options")
            ))
            .await;
        if let Some(c) = rows.first().and_then(|r| r.first()) {
            return to_int(&eq_db_repos::latin1_decode(
                c.as_deref().unwrap_or_default(),
            )) != 0;
        }
        match option {
            OPTION_SPAWN_MESSAGE_TELL | OPTION_SPAWN_MESSAGE_CLASS_SPECIFIC => true,
            OPTION_AUTO_DEFEND => self.rules.b("Bots:AllowOwnerOptionAutoDefend"),
            _ => false,
        }
    }

    /// `Bot::OwnerMessage` (bot.cpp): "<bot> tells you, '<message>'" in `Chat::Tell`.
    pub(crate) fn bot_owner_message(&mut self, bot: u16, text: &str) {
        let Some(owner) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
        else {
            return;
        };
        let name = self.bot_name_of(bot);
        self.bot_msg(owner, chat::TELL, &format!("{name} tells you, '{text}'"));
    }

    /// `Bot::RaidGroupSay(msg)` (bot.cpp:7943): GENERIC_SAY in `Chat::PetResponse` to the raid or group's
    /// clients, else to the owner.
    pub(crate) fn bot_raid_group_say(&mut self, bot: u16, text: &str) {
        // GetTempSpellType() != UINT16_MAX && !GetSpellTypeAnnounceCast(GetTempSpellType()): silent
        if let Some(ai) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| &b.spell_ai)
            && ai.temp_spell_type != u16::MAX
            && ai
                .type_setting(ai.temp_spell_type)
                .is_none_or(|s| s.announce_cast == 0)
        {
            return;
        }
        let (grouped, stored, owner) = {
            let Some(b) = self.entity.npcs.get(&bot).and_then(|n| n.bot.as_deref()) else {
                return;
            };
            (b.raid.grouped, b.raid.stored_raid, b.owner)
        };
        let name = self.entity.npcs[&bot].name.clone();
        let bot_name = self.mob_latin1_name(bot).unwrap_or_default();
        // the clients of the raid (the stored raid first), else of the group, else the owner
        let to: Vec<u16> = if grouped {
            stored
                .or_else(|| self.raid_id_of(&bot_name))
                .and_then(|rid| self.raids.raids.get(&rid))
                .map(|r| {
                    r.members
                        .iter()
                        .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                        .collect()
                })
                .unwrap_or_default()
        } else if let Some(g) = self.groups.get_group_by_client_name(&bot_name) {
            g.members
                .iter()
                .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                .collect()
        } else {
            owner.into_iter().collect()
        };
        for c in to {
            self.filtered_message_string(
                c,
                Some(bot),
                chat::PET_RESPONSE,
                crate::filtered_msgs::F_SOCIALS,
                GENERIC_SAY,
                &[&name, text.as_bytes()],
            );
        }
    }

    /// `bot_command_stance` (bot_bot.cpp:1063)
    #[allow(clippy::field_reassign_with_default)] // the C++ fills `BotCommandHelpParams` field by field
    pub(crate) async fn bot_command_stance(&mut self, id: u16, sep: &Sep) {
        use crate::bot::stance;
        if self.bot_alias_fail(id, "bot_command_stance", &sep.a(0), "botstance") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Change a bot's stance to control the way it behaves.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let n = |s: u8| format!("{} (#{s})", stance_name(s));
            let mut p = crate::gmcmd_rest::CommandHelp::default();
            p.description = vec!["Change a bot's stance to control the way it behaves.".into()];
            p.notes = vec![
                "- Changing a stance will reset all settings to match that stance type.".into(),
                "- Any changes made will only save to that stance for future use.".into(),
                format!(
                    "- {} will tell Non-Warrior classes to taunt automatically.",
                    n(stance::AGGRESSIVE)
                ),
                "<br>".into(),
                "Available stances:".into(),
                format!(
                    "{}, {}, {}, {}, {}, {}, {}",
                    n(stance::PASSIVE),
                    n(stance::BALANCED),
                    n(stance::EFFICIENT),
                    n(stance::AGGRESSIVE),
                    n(stance::ASSIST),
                    n(stance::BURN),
                    n(stance::AE_BURN)
                ),
                "<br>".into(),
                format!(
                    "- {} - Idle. Does not cast or engage in combat.",
                    n(stance::PASSIVE)
                ),
                format!(
                    "- {} [Default] - Overall balance and casts most spell types by default.",
                    n(stance::BALANCED)
                ),
                format!(
                    "- {} - More mana and aggro efficient (SKs will still cast hate line). Longer delays between detrimental spells, thresholds adjusted to cast less often.",
                    n(stance::EFFICIENT)
                ),
                format!(
                    "- {} - Much more aggressive in their cast times and thresholds. More DPS, debuffs and slow but a higher risk of snagging aggro.",
                    n(stance::AGGRESSIVE)
                ),
                format!(
                    "- {} - Support role. Most offensive spell types are disabled. Focused on heals, cures, CC, debuffs and slows.",
                    n(stance::ASSIST)
                ),
                format!(
                    "- {} - Murder. Doesn't care about aggro, just wants to kill. DPS Machine.",
                    n(stance::BURN)
                ),
                format!(
                    "- {} - Murder EVERYTHING. Doesn't care about aggro, casts AEs. Everything must die ASAP.",
                    n(stance::AE_BURN)
                ),
            ];
            p.example_format = vec![format!("{arg0} [current | value]")];
            p.examples_one = vec![
                "To set all bots to BurnAE:".into(),
                format!("{arg0} {} spawned {}", stance::AGGRESSIVE, 5),
            ];
            p.examples_two = vec![
                "To set all Shadowknights to Aggressive:".into(),
                format!("{arg0} {} byclass {}", stance::AGGRESSIVE, 5),
            ];
            p.examples_three = vec![
                "To check the current stances of all bots:".into(),
                format!("{arg0} current spawned"),
            ];
            p.actionables = vec![
                "target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into(),
            ];
            let text = self.command_help_window(&p);
            // `popup_text = DialogueWindow::Table(popup_text)`
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            return;
        }
        let mut ab_arg = 1;
        let mut current = false;
        let mut value = 0u8;
        let arg1 = sep.a(1);
        if sep.is_number(1) {
            ab_arg += 1;
            value = to_int(&arg1) as u8;
            if !is_valid_bot_stance(value) {
                let link = crate::data_bucket::saylink_text(
                    &self.db,
                    &format!("{arg0} help"),
                    true,
                    &format!("{arg0} help"),
                )
                .await;
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    &format!(
                        "You must choose a valid stance ID, use {link} for information regarding this command."
                    ),
                );
                return;
            }
        } else if arg1 == "current" {
            ab_arg += 1;
            current = true;
        } else {
            let link = crate::data_bucket::saylink_text(
                &self.db,
                &format!("{arg0} help"),
                true,
                &format!("{arg0} help"),
            )
            .await;
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Incorrect argument, use {link} for information regarding this command."),
            );
            return;
        }
        let a = sep.a(ab_arg);
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(ab_arg + 1);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &a,
            abm::TYPE1,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if t == AbType::None {
            return;
        }
        let (mut first, mut ok) = (None, 0);
        for &b in &sbl {
            first.get_or_insert(b);
            let name = self.bot_name_of(b);
            let cur = self.entity.npcs[&b].bot.as_deref().map_or(0, |s| s.stance);
            if current {
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!(
                        "{name} says, 'My current stance is {} ({cur}).'",
                        stance_name(cur)
                    ),
                );
                continue;
            }
            self.bot_save(b).await;
            if let Some(s) = self
                .entity
                .npcs
                .get_mut(&b)
                .and_then(|n| n.bot.as_deref_mut())
            {
                s.stance = value;
            }
            self.bot_load_stance_settings(b).await;
            // warriors, paladins and shadow knights on an aggressive stance taunt, and so do their pets
            let class = self.entity.npcs[&b].class_;
            let taunt = matches!(class, 1 | 3 | 5) && value == crate::bot::stance::AGGRESSIVE;
            if let Some(n) = self.entity.npcs.get_mut(&b) {
                n.taunting = taunt;
            }
            if let Some(pet) = self.pet_of(b) {
                let can = self.entity.npcs.get(&pet).is_some_and(|n| {
                    self.combat_data
                        .cap(n.class_, n.level, super::actions::SKILL_TAUNT)
                        != 0
                });
                if can && let Some(n) = self.entity.npcs.get_mut(&pet) {
                    n.set_taunting(taunt);
                }
            }
            self.bot_save(b).await;
            ok += 1;
        }
        if current {
            return;
        }
        if ok == 1
            && let Some(f) = first
        {
            let name = self.bot_name_of(f);
            self.bot_msg(
                id,
                chat::GREEN,
                &format!(
                    "{name} says, 'I am now set to the stance [{}].'",
                    stance_name(value)
                ),
            );
        } else {
            self.bot_msg(
                id,
                chat::GREEN,
                &format!(
                    "{ok} of your bots are now set to the stance [{}].",
                    stance_name(value)
                ),
            );
        }
    }
}

/// `Client::BotOwnerOption`
pub const OPTION_DEATH_MARQUEE: u16 = 0;
pub const OPTION_SPAWN_MESSAGE_SAY: u16 = 2;
pub const OPTION_SPAWN_MESSAGE_TELL: u16 = 3;
pub const OPTION_SPAWN_MESSAGE_CLASS_SPECIFIC: u16 = 4;
pub const OPTION_AUTO_DEFEND: u16 = 6;
pub const OPTION_BUFF_COUNTER: u16 = 7;
/// `GENERIC_SAY` (zone/string_ids.h:233): "%1 says '%2'"
const GENERIC_SAY: u32 = 1032;

impl Server {
    /// `Bot::LoadDefaultBotSettings()` and `BotDatabase::LoadBotSettings(bot)` for the bot's (new) stance: the base
    /// settings and the spell type settings go to the defaults of the class and stance, then the saved rows of the
    /// stance are applied.
    async fn bot_load_stance_settings(&mut self, bot: u16) {
        let Some((bot_id, class, stance_id)) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref().map(|b| (b.bot_id, n.class_, b.stance)))
        else {
            return;
        };
        let rows = crate::bot::spells::state::load_settings_rows(&self.db, bot_id, stance_id).await;
        let rules = self.rules.clone();
        let defaults = crate::bot::spells::settings::Defaults {
            class,
            rules: &rules,
            in_combat_buff_held: false,
        };
        let type_settings = defaults.spell_settings(stance_id);
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            for i in
                crate::bot::spells::settings::base::START..=crate::bot::spells::settings::base::END
            {
                b.set_base_setting(i, defaults.base_setting(i, stance_id), &rules);
            }
            b.spell_ai.type_settings = type_settings;
            b.apply_settings_rows(&rows, &rules);
        }
    }
}
