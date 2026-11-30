//! account_flags_repository.h, adventure_stats_repository.h, command_subsettings_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected};
use crate::tables::account_flags::AccountFlags;
use crate::tables::adventure_stats::AdventureStats;
use crate::tables::command_subsettings::CommandSubsettings;
use crate::{Repo, escape};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LDoNTheme {
    Guk = 1,
    Mir = 2,
    Mmc = 3,
    Ruj = 4,
    Tak = 5,
}

impl LDoNTheme {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Guk => "guk_",
            Self::Mir => "mir_",
            Self::Mmc => "mmc_",
            Self::Ruj => "ruj_",
            Self::Tak => "tak_",
        }
    }
}

pub const QUEST_TROUPE: u32 = 80;

impl Repo<AccountFlags> {
    pub fn clear_flag_sql(&self, accid: u32, flag: &str) -> String {
        format!(
            "DELETE FROM {} WHERE p_accid = {} AND p_flag = '{}'",
            self.table_name(),
            accid,
            escape(flag)
        )
    }

    pub async fn clear_flag(&self, db: &mut impl Queryable, accid: u32, flag: &str) -> R<u64> {
        query_affected(db, &self.clear_flag_sql(accid, flag)).await
    }

    pub fn replace_flag_sql(&self, accid: u32, flag: &str, value: &str) -> String {
        format!(
            "REPLACE INTO {} ({}) VALUES ({}, '{}', '{}')",
            self.table_name(),
            self.columns_raw(),
            accid,
            escape(flag),
            escape(value)
        )
    }

    pub async fn replace_flag(
        &self,
        db: &mut impl Queryable,
        accid: u32,
        flag: &str,
        value: &str,
    ) -> R<u64> {
        query_affected(db, &self.replace_flag_sql(accid, flag, value)).await
    }
}

impl Repo<AdventureStats> {
    pub async fn update_adventure_stats_entry(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        theme: LDoNTheme,
        is_win: bool,
        is_remove: bool,
    ) -> R<u64> {
        let field = format!(
            "{}{}",
            theme.prefix(),
            if is_win { "wins" } else { "losses" }
        );
        let e = self.find_one(db, character_id).await?;
        let exists = e.player_id != 0;

        if !exists && !is_remove {
            let sql = format!(
                "INSERT INTO `{}` SET `{}` = 1, `{}` = {}",
                self.table_name(),
                field,
                self.primary_key(),
                character_id
            );
            return query_affected(db, &sql).await;
        }

        if !exists && is_remove {
            return Ok(0);
        }

        let op = if is_remove { "-" } else { "+" };
        let sql = format!(
            "UPDATE `{}` SET `{}` = `{}` {} 1 WHERE `{}` = {}",
            self.table_name(),
            field,
            field,
            op,
            self.primary_key(),
            character_id
        );
        query_affected(db, &sql).await
    }
}

pub static STATIC_COMMAND_SUBSETTINGS: &[(&str, &str, u32, &str)] = &[
    ("find", "aa", QUEST_TROUPE, "findaa"),
    ("find", "account", QUEST_TROUPE, "findaccount"),
    ("find", "body_type", QUEST_TROUPE, "findbodytype"),
    ("find", "bug_category", QUEST_TROUPE, "findbugcategory"),
    ("find", "character", QUEST_TROUPE, "findcharacter"),
    ("find", "class", QUEST_TROUPE, "findclass"),
    (
        "find",
        "comparison_type",
        QUEST_TROUPE,
        "findcomparisontype",
    ),
    ("find", "currency", QUEST_TROUPE, "findcurrency"),
    ("find", "deity", QUEST_TROUPE, "finddeity"),
    ("find", "emote", QUEST_TROUPE, "findemote"),
    ("find", "faction", QUEST_TROUPE, "findfaction"),
    ("find", "item", QUEST_TROUPE, "fi|finditem|itemsearch"),
    ("find", "language", QUEST_TROUPE, "findlanguage"),
    ("find", "npc_type", QUEST_TROUPE, "fn|findnpc|findnpctype"),
    ("find", "object_type", QUEST_TROUPE, "findobjecttype"),
    ("find", "race", QUEST_TROUPE, "findrace"),
    ("find", "recipe", QUEST_TROUPE, "findrecipe"),
    ("find", "skill", QUEST_TROUPE, "findskill"),
    (
        "find",
        "special_ability",
        QUEST_TROUPE,
        "fsa|findspecialability",
    ),
    ("find", "stance", QUEST_TROUPE, "findstance"),
    ("find", "spell", QUEST_TROUPE, "fs|findspell"),
    ("find", "task", QUEST_TROUPE, "findtask"),
    ("find", "zone", QUEST_TROUPE, "fz|findzone"),
    ("set", "aa_exp", QUEST_TROUPE, "setaaxp|setaaexp"),
    ("set", "aa_points", QUEST_TROUPE, "setaapts|setaapoints"),
    ("set", "account_status", QUEST_TROUPE, "status"),
    ("set", "anonymous", QUEST_TROUPE, "anon"),
    ("set", "base_stats", QUEST_TROUPE, "setbasestats"),
    ("set", "beard", QUEST_TROUPE, "beard"),
    ("set", "beard_color", QUEST_TROUPE, "beardcolor"),
    ("set", "class", QUEST_TROUPE, "setclass"),
    ("set", "deity", QUEST_TROUPE, "setdeity"),
    ("set", "drakkin_details", QUEST_TROUPE, "details"),
    ("set", "drakkin_heritage", QUEST_TROUPE, "heritage"),
    ("set", "drakkin_tattoo", QUEST_TROUPE, "tattoo"),
    ("set", "endurance", QUEST_TROUPE, "setendurance"),
    ("set", "endurance_full", QUEST_TROUPE, "endurance"),
    ("set", "exp", QUEST_TROUPE, "setexp|setxp"),
    (
        "set",
        "eye_color_one",
        QUEST_TROUPE,
        "eyecolor1|eyecolorone",
    ),
    (
        "set",
        "eye_color_two",
        QUEST_TROUPE,
        "eyecolor2|eyecolortwo",
    ),
    ("set", "face", QUEST_TROUPE, "face"),
    ("set", "faction", QUEST_TROUPE, "setfaction"),
    ("set", "gender", QUEST_TROUPE, "gender"),
    ("set", "hair_color", QUEST_TROUPE, "haircolor"),
    ("set", "hair_style", QUEST_TROUPE, "hairstyle"),
    ("set", "helm_texture", QUEST_TROUPE, "helmtexture"),
    ("set", "hp", QUEST_TROUPE, "sethp"),
    ("set", "hp_full", QUEST_TROUPE, "hp"),
    ("set", "language", QUEST_TROUPE, "setlanguage|setlang"),
    (
        "set",
        "language_all",
        QUEST_TROUPE,
        "setalllanguages|setlanguagesall",
    ),
    ("set", "last_name", QUEST_TROUPE, "lastname"),
    ("set", "level", QUEST_TROUPE, "level"),
    ("set", "loginserver_info", QUEST_TROUPE, "setlsinfo"),
    ("set", "mana", QUEST_TROUPE, "setmana"),
    ("set", "mana_full", QUEST_TROUPE, "mana"),
    ("set", "motd", QUEST_TROUPE, "motd"),
    ("set", "name", QUEST_TROUPE, "name"),
    ("set", "ooc_mute", QUEST_TROUPE, "oocmute"),
    ("set", "password", QUEST_TROUPE, "setpass"),
    ("set", "pvp", QUEST_TROUPE, "pvp"),
    ("set", "pvp_points", QUEST_TROUPE, "setpvppoints"),
    ("set", "race", QUEST_TROUPE, "race"),
    ("set", "race_permanent", QUEST_TROUPE, "permarace"),
    (
        "set",
        "server_locked",
        QUEST_TROUPE,
        "lock|serverlock|serverunlock|unlock",
    ),
    ("set", "skill", QUEST_TROUPE, "setskill"),
    (
        "set",
        "skill_all",
        QUEST_TROUPE,
        "setallskill|setallskills|setskillall",
    ),
    ("set", "skill_all_max", QUEST_TROUPE, "maxskills"),
    ("set", "start_zone", QUEST_TROUPE, "setstartzone"),
    ("set", "temporary_name", QUEST_TROUPE, "tempname"),
    ("set", "texture", QUEST_TROUPE, "texture"),
    ("set", "time", QUEST_TROUPE, "time"),
    ("set", "time_zone", QUEST_TROUPE, "timezone"),
    ("set", "title", QUEST_TROUPE, "title"),
    ("set", "title_suffix", QUEST_TROUPE, "titlesuffix"),
    ("set", "weather", QUEST_TROUPE, "weather"),
    (
        "set",
        "zone",
        QUEST_TROUPE,
        "zclip|zcolor|zheader|zonelock|zsafecoords|zsky|zunderworld",
    ),
    ("show", "aas", QUEST_TROUPE, "showaas"),
    ("show", "aa_points", QUEST_TROUPE, "showaapoints|showaapts"),
    ("show", "auto_login", QUEST_TROUPE, "showautologin"),
    ("show", "aggro", QUEST_TROUPE, "aggro"),
    ("show", "buffs", QUEST_TROUPE, "showbuffs"),
    (
        "show",
        "buried_corpse_count",
        QUEST_TROUPE,
        "getplayerburiedcorpsecount",
    ),
    ("show", "client_version_summary", QUEST_TROUPE, "cvs"),
    ("show", "currencies", QUEST_TROUPE, "viewcurrencies"),
    ("show", "distance", QUEST_TROUPE, "distance"),
    ("show", "doors", QUEST_TROUPE, "showdoors"),
    (
        "show",
        "dynamic_zones",
        QUEST_TROUPE,
        "showdz|showdzs|showdynamiczones",
    ),
    ("show", "emotes", QUEST_TROUPE, "viewemotes"),
    (
        "show",
        "exp_modifiers",
        QUEST_TROUPE,
        "showexpmods|showxpmods",
    ),
    ("show", "faction", QUEST_TROUPE, "viewfaction"),
    (
        "show",
        "global_characters",
        QUEST_TROUPE,
        "globalcharacters",
    ),
    ("show", "guild", QUEST_TROUPE, "showguild"),
    ("show", "guild_bank", QUEST_TROUPE, "showguildbank"),
    ("show", "hidden", QUEST_TROUPE, "showhidden"),
    ("show", "instance", QUEST_TROUPE, "showinstance"),
    (
        "show",
        "inventory",
        QUEST_TROUPE,
        "inv|inventory|viewinventory",
    ),
    (
        "show",
        "inventory_snapshots",
        QUEST_TROUPE,
        "viewinvsnapshots",
    ),
    ("show", "ip_exemptions", QUEST_TROUPE, "ipexemptions"),
    ("show", "item", QUEST_TROUPE, "viewitem"),
    ("show", "leaders", QUEST_TROUPE, "showleaders"),
    ("show", "level", QUEST_TROUPE, "showlevel"),
    (
        "show",
        "loginserver_accounts",
        QUEST_TROUPE,
        "showlsaccounts",
    ),
    ("show", "loginserver_admins", QUEST_TROUPE, "showlsadmins"),
    (
        "show",
        "loginserver_world_servers",
        QUEST_TROUPE,
        "showlsworldservers",
    ),
    ("show", "loot", QUEST_TROUPE, "viewloot"),
    ("show", "mercenaries", QUEST_TROUPE, "showmercs"),
    ("show", "mercenary_stats", QUEST_TROUPE, "showmercstats"),
    ("show", "merchant", QUEST_TROUPE, "viewmerchant"),
    ("show", "names", QUEST_TROUPE, "shownames"),
    ("show", "navigation_paths", QUEST_TROUPE, "showpaths"),
    ("show", "npc_details", QUEST_TROUPE, "npcdetails"),
    ("show", "npc_drop_chances", QUEST_TROUPE, "npcdropchances"),
    ("show", "npc_emotes", QUEST_TROUPE, "shownpcemotes"),
    ("show", "npc_loot", QUEST_TROUPE, "shownpcloot"),
    ("show", "npc_scale", QUEST_TROUPE, "shownpcscale"),
    ("show", "npc_spells", QUEST_TROUPE, "shownpcspells"),
    ("show", "npc_stats", QUEST_TROUPE, "shownpcstats"),
    ("show", "petition", QUEST_TROUPE, "viewpetition"),
    ("show", "petition_info", QUEST_TROUPE, "petitioninfo"),
    ("show", "proximity", QUEST_TROUPE, "proximity"),
    ("show", "quest_errors", QUEST_TROUPE, "questerrors"),
    ("show", "quest_globals", QUEST_TROUPE, "globalview"),
    ("show", "recipe", QUEST_TROUPE, "viewrecipe"),
    ("show", "server_info", QUEST_TROUPE, "serverinfo"),
    ("show", "skills", QUEST_TROUPE, "showskills"),
    ("show", "spawn_status", QUEST_TROUPE, "spawnstatus"),
    ("show", "spells", QUEST_TROUPE, "showspells"),
    ("show", "spells_list", QUEST_TROUPE, "showspellslist"),
    ("show", "stats", QUEST_TROUPE, "showstats"),
    ("show", "timers", QUEST_TROUPE, "timers"),
    ("show", "traps", QUEST_TROUPE, "trapinfo"),
    ("show", "uptime", QUEST_TROUPE, "uptime"),
    ("show", "variable", QUEST_TROUPE, "getvariable"),
    ("show", "version", QUEST_TROUPE, "version"),
    ("show", "waypoints", QUEST_TROUPE, "wpinfo"),
    ("show", "who", QUEST_TROUPE, "who"),
    ("show", "xtargets", QUEST_TROUPE, "xtargets"),
    (
        "show",
        "zone_global_loot",
        QUEST_TROUPE,
        "showzonegloballoot",
    ),
    ("show", "zone_loot", QUEST_TROUPE, "viewzoneloot"),
    ("show", "zone_points", QUEST_TROUPE, "showzonepoints"),
    ("show", "zone_stats", QUEST_TROUPE, "zstats"),
    ("show", "zone_status", QUEST_TROUPE, "zonestatus"),
];

impl Repo<CommandSubsettings> {
    pub async fn get_all(&self, db: &mut impl Queryable) -> R<Vec<CommandSubsettings>> {
        let mut db_records = self.all(db).await?;
        let mut new_records = Vec::new();
        for &(p_cmd, s_cmd, access, aliases) in STATIC_COMMAND_SUBSETTINGS {
            if !db_records
                .iter()
                .any(|r| r.parent_command == p_cmd && r.sub_command == s_cmd)
            {
                new_records.push(CommandSubsettings {
                    id: 0,
                    parent_command: p_cmd.to_string(),
                    sub_command: s_cmd.to_string(),
                    access_level: access,
                    top_level_aliases: aliases.to_string(),
                });
            }
        }
        if !new_records.is_empty() {
            self.insert_many(db, &new_records).await?;
            db_records = self.all(db).await?;
        }

        let mut any_deleted = false;
        for r in &db_records {
            let in_static = STATIC_COMMAND_SUBSETTINGS
                .iter()
                .any(|&(p, s, _, _)| p == r.parent_command && s == r.sub_command);
            if !in_static {
                let sql = format!(
                    "DELETE FROM {} WHERE parent_command = '{}' AND sub_command = '{}'",
                    self.table_name(),
                    escape(&r.parent_command),
                    escape(&r.sub_command)
                );
                query_affected(db, &sql).await?;
                any_deleted = true;
            }
        }
        if any_deleted {
            db_records = self.all(db).await?;
        }
        Ok(db_records)
    }
}
