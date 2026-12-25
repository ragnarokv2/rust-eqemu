//! The character calls world makes (common/database.cpp, shareddb.cpp, database_instances.cpp,
//! world/worlddb.cpp), on [`Db`].

use eq_db_repos::tables::account::Account;
use eq_db_repos::tables::character_data::CharacterData;
use eq_db_repos::{Cells, Entity, escape};

use crate::db::Db;

impl Db {
    pub async fn replace_one<T: Entity>(&self, e: &T) -> u64 {
        let Some(mut c) = self.conn().await else {
            return 0;
        };
        match self.repo::<T>().replace_one(&mut c, e).await {
            Ok(n) => n,
            Err(err) => {
                eq_log::error!("[db] {} ReplaceOne failed: {err}", T::TABLE);
                0
            }
        }
    }

    pub async fn replace_many<T: Entity>(&self, v: &[T]) -> u64 {
        if v.is_empty() {
            return 0;
        }
        let Some(mut c) = self.conn().await else {
            return 0;
        };
        match self.repo::<T>().replace_many(&mut c, v).await {
            Ok(n) => n,
            Err(err) => {
                eq_log::error!("[db] {} ReplaceMany failed: {err}", T::TABLE);
                0
            }
        }
    }

    pub async fn insert_many<T: Entity>(&self, v: &[T]) -> u64 {
        if v.is_empty() {
            return 0;
        }
        let Some(mut c) = self.conn().await else {
            return 0;
        };
        match self.repo::<T>().insert_many(&mut c, v).await {
            Ok(n) => n,
            Err(err) => {
                eq_log::error!("[db] {} InsertMany failed: {err}", T::TABLE);
                0
            }
        }
    }

    /// InsertOne: the entity with its new key (NewEntity on failure)
    pub async fn insert_one<T: Entity>(&self, e: &T) -> T {
        let Some(mut c) = self.conn().await else {
            return T::default();
        };
        match self.repo::<T>().insert_one(&mut c, e.clone()).await {
            Ok(e) => e,
            Err(err) => {
                eq_log::error!("[db] {} InsertOne failed: {err}", T::TABLE);
                T::default()
            }
        }
    }

    pub async fn find_one<T: Entity>(&self, id: T::Key) -> T {
        let Some(mut c) = self.conn().await else {
            return T::default();
        };
        self.repo::<T>()
            .find_one(&mut c, id)
            .await
            .unwrap_or_default()
    }

    pub async fn update_one<T: Entity>(&self, e: &T) -> u64 {
        let Some(mut c) = self.conn().await else {
            return 0;
        };
        self.repo::<T>().update_one(&mut c, e).await.unwrap_or(0)
    }

    fn by_name(name: &str) -> String {
        format!("`name` = '{}'", escape(name))
    }

    /// GetCharacterID
    pub async fn character_id(&self, name: &str) -> u32 {
        let l: Vec<CharacterData> = self.get_where(&Self::by_name(name)).await;
        l.first().map_or(0, |e| e.id)
    }

    /// GetAccountIDByChar
    pub async fn account_id_by_char(&self, name: &str) -> u32 {
        let l: Vec<CharacterData> = self.get_where(&Self::by_name(name)).await;
        l.first().map_or(0, |e| e.account_id as u32)
    }

    /// GetAllCharactersForAccount
    pub async fn characters_for_account(&self, account_id: u32) -> Vec<CharacterData> {
        self.get_where(&format!(
            "`account_id` = {account_id} AND `deleted_at` IS NULL ORDER BY `name`"
        ))
        .await
    }

    /// CheckNameFilter (given names)
    pub async fn check_name_filter(&self, name: &str, char_ok: impl Fn(u8) -> bool) -> bool {
        let b = name.as_bytes();
        if b.len() < 4 || b.len() > 15 {
            return false;
        }
        if !b.iter().all(|&c| char_ok(c)) {
            return false;
        }
        let mut run = (0u8, 0u8);
        for &c in b {
            run = if c == run.0 { (c, run.1 + 1) } else { (c, 1) };
            if run.1 > 2 {
                return false;
            }
        }
        let lower = name.to_ascii_lowercase();
        let filters = self
            .rows(&format!("SELECT name FROM {}", self.t("name_filter")))
            .await;
        !filters
            .iter()
            .any(|r| lower.contains(&Cells(r).string(0, "").to_ascii_lowercase()))
    }

    /// ReserveName: free among bots, characters, NPCs and pet names, then a placeholder row
    pub async fn reserve_name(
        &self,
        account_id: u32,
        name: &str,
        rules: &crate::rules::Rules,
    ) -> bool {
        let w = Self::by_name(name);
        if rules.b("Bots:Enabled")
            && !self
                .rows(&format!("SELECT 1 FROM bot_data WHERE {w}"))
                .await
                .is_empty()
        {
            return false;
        }
        for t in ["character_data", "npc_types", "character_pet_name"] {
            if !self
                .rows(&format!("SELECT 1 FROM {} WHERE {w} LIMIT 1", self.t(t)))
                .await
                .is_empty()
            {
                eq_log::info!(
                    "[db] Account [{account_id}] requested name [{name}] but name is already taken ({t})"
                );
                return false;
            }
        }
        let e = CharacterData {
            account_id: account_id as i32,
            name: name.to_string(),
            ..Default::default()
        };
        let e = self.insert_one(&e).await;
        if e.id == 0 {
            return false;
        }
        let guild = rules.i("Character:DefaultGuild") as u32;
        let rank = rules.i("Character:DefaultGuildRank").clamp(0, 8) as u8;
        if guild != 0 {
            let g = eq_db_repos::tables::guild_members::GuildMembers {
                char_id: e.id as _,
                guild_id: guild as _,
                rank_: rank as _,
                ..Default::default()
            };
            self.insert_one(&g).await;
        }
        true
    }

    /// DeleteCharacter (soft delete renames; hard delete clears every character table)
    pub async fn delete_character(
        &self,
        name: &str,
        rules: &crate::rules::Rules,
        extra_tables: &[(&str, &str)],
    ) -> bool {
        if name.is_empty() {
            return false;
        }
        let l: Vec<CharacterData> = self.get_where(&Self::by_name(name)).await;
        let Some(e) = l.first() else { return false };
        if e.id == 0 {
            return false;
        }
        if rules.b("Character:SoftDeletes") {
            let mut sql = vec![format!(
                "UPDATE {} SET name = SUBSTRING(CONCAT(name, '-deleted-', {sql_unix}), 1, 64), deleted_at = {sql_now} WHERE id = {}",
                self.t("character_data"),
                e.id,
                sql_now = eq_clock::sql_now(),
                sql_unix = eq_clock::sql_unix_time()
            )];
            if rules.b("Bots:Enabled") {
                sql.push(format!(
                    "UPDATE bot_data SET name = SUBSTRING(CONCAT(name, '-deleted-', {sql_unix}), 1, 64) WHERE owner_id = {}",
                    e.id,
                    sql_unix = eq_clock::sql_unix_time()
                ));
            }
            return self.all_or_nothing(&sql).await;
        }
        // Guard: all or nothing, a character is not left without some of its tables
        let sql: Vec<String> = CHARACTER_TABLES
            .iter()
            .chain(extra_tables)
            .map(|(t, col)| format!("DELETE FROM {} WHERE {col} = {}", self.t(t), e.id))
            .collect();
        self.all_or_nothing(&sql).await
    }

    /// LoginIP
    pub async fn login_ip(&self, account_id: u32, ip: &str) {
        self.exec(&format!(
            "INSERT INTO {} SET `accid` = {}, `ip` = '{}' ON DUPLICATE KEY UPDATE count = (count + 1), lastused = {sql_now}",
            self.t("account_ip"),
            account_id,
            escape(ip),
            sql_now = eq_clock::sql_now()
        ))
        .await;
    }

    /// CheckBannedIPs: true = banned (also when the query fails, as in the C++)
    pub async fn check_banned_ip(&self, ip: &str) -> bool {
        let sql = format!(
            "SELECT `ip_address` FROM `{}` WHERE `ip_address` = '{}'",
            self.t("banned_ips"),
            escape(ip)
        );
        let Some(mut c) = self.conn().await else {
            return true;
        };
        match eq_db_repos::repo::query_raw(&mut c, &sql).await {
            Ok(r) => !r.is_empty(),
            Err(_) => true,
        }
    }

    pub async fn check_gm_ip(&self, ip: &str, account_id: u32) -> bool {
        !self
            .rows(&format!(
                "SELECT `name`, `account_id`, `ip_address` FROM `{}` WHERE `ip_address` = '{}' AND `account_id` = {}",
                self.t("gm_ips"),
                escape(ip),
                account_id
            ))
            .await
            .is_empty()
    }

    /// SetAccountCRCField
    pub async fn set_account_crc(&self, account_id: u32, field: &str, v: u64) {
        let mut e: Account = self.find_one(account_id as i32).await;
        match field {
            "crc_basedata" => e.crc_basedata = v.to_string(),
            "crc_eqgame" => e.crc_eqgame = v.to_string(),
            "crc_skillcaps" => e.crc_skillcaps = v.to_string(),
            _ => {}
        }
        self.update_one(&e).await;
    }

    pub async fn update_live_char(&self, name: &str, account_id: u32) {
        let mut e: Account = self.find_one(account_id as i32).await;
        if e.id == 0 {
            return;
        }
        e.charname = name.to_string();
        self.update_one(&e).await;
    }

    pub async fn live_char(&self, account_id: u32) -> String {
        let e: Account = self.find_one(account_id as i32).await;
        if e.id != 0 { e.charname } else { String::new() }
    }

    pub async fn auto_login_char(&self, account_id: u32) -> String {
        let e: Account = self.find_one(account_id as i32).await;
        e.auto_login_charname
    }

    /// SetLoginFlags(id, false, false, ingame)
    pub async fn set_login_flags(&self, char_id: u32, ingame: u8) {
        let mut e: CharacterData = self.find_one(char_id).await;
        e.ingame = ingame;
        e.lfg = 0;
        e.lfp = 0;
        self.update_one(&e).await;
    }

    /// MoveCharacterToZone (x/y/z -1)
    pub async fn move_character_to_zone(&self, char_id: u32, zone_id: u32) {
        let mut e: CharacterData = self.find_one(char_id).await;
        e.zone_id = zone_id;
        e.x = -1.0;
        e.y = -1.0;
        e.z = -1.0;
        self.update_one(&e).await;
    }

    /// WorldDatabase::MoveCharacterToBind: the bind's zone id (0 when there is none)
    pub async fn move_character_to_bind(&self, char_id: u32, bind: u8) -> u32 {
        let bind = if bind > 4 { 0 } else { bind };
        let rows = self
            .rows(&format!(
                "SELECT zone_id, instance_id, x, y, z, heading FROM {} WHERE id = {} AND slot = {} LIMIT 1",
                self.t("character_bind"),
                char_id as i32,
                bind
            ))
            .await;
        let Some(r) = rows.first() else { return 0 };
        let c = Cells(r);
        let i = |n| eq_db_repos::ext::to_int(&c.string(n, ""));
        let f = |n| crate::rules::to_float(&c.string(n, "")) as f64;
        let zone = i(0);
        self.exec(&format!(
            "UPDATE `{}` SET `zone_id` = {}, `zone_instance` = {}, `x` = {}, `y` = {}, `z` = {}, `heading` = {} WHERE `id` = {}",
            self.t("character_data"),
            zone,
            i(1),
            f(2),
            f(3),
            f(4),
            f(5),
            char_id as i32
        ))
        .await;
        zone as u32
    }

    /// MoveCharacterToInstanceSafeReturn
    pub async fn move_character_to_instance_safe_return(
        &self,
        char_id: u32,
        zone: u32,
        inst: u32,
    ) -> u32 {
        let rows = self
            .rows(&format!(
                "SELECT safe_zone_id, safe_x, safe_y, safe_z, safe_heading FROM {} WHERE character_id = {} AND instance_zone_id = {} AND instance_id = {} AND safe_zone_id > 0",
                self.t("character_instance_safereturns"),
                char_id as i32,
                zone as i32,
                inst as i32
            ))
            .await;
        let mut z = 0;
        if let Some(r) = rows.first() {
            let c = Cells(r);
            let sz = c.u32(0, 0);
            let n = self
                .exec(&format!(
                    "UPDATE {} SET zone_id = {}, zone_instance = 0, x = {}, y = {}, z = {}, heading = {} WHERE id = {};",
                    self.t("character_data"),
                    sz,
                    c.f32(1, 0.0),
                    c.f32(2, 0.0),
                    c.f32(3, 0.0),
                    c.f32(4, 0.0),
                    char_id as i32
                ))
                .await;
            if n > 0 {
                z = sz;
            }
        }
        if z == 0 {
            z = self.move_character_to_bind(char_id, 0).await;
        }
        z
    }

    /// VerifyInstanceAlive: global or the character's, and not expired (an expired one is deleted)
    pub async fn verify_instance_alive(&self, inst: u32, char_id: u32) -> bool {
        let rows = self
            .rows(&format!(
                "SELECT is_global, never_expires, (start_time + duration) <= {sql_unix} FROM {} WHERE id = {}",
                self.t("instance_list"),
                inst as u16,
                sql_unix = eq_clock::sql_unix_time()
            ))
            .await;
        let global = rows.first().is_some_and(|r| Cells(r).i32(0, 0) == 1);
        if !global
            && self
                .rows(&format!(
                    "SELECT id FROM {} WHERE id = {} AND charid = {}",
                    self.t("instance_list_player"),
                    inst as u16,
                    char_id
                ))
                .await
                .is_empty()
        {
            return false;
        }
        let Some(r) = rows.first() else { return false };
        let c = Cells(r);
        if c.i32(1, 0) == 0 && c.i32(2, 0) == 1 {
            self.exec(&format!(
                "DELETE FROM {} WHERE id = {}",
                self.t("instance_list"),
                inst as u16
            ))
            .await;
            self.exec(&format!(
                "DELETE FROM {} WHERE id = {}",
                self.t("instance_list_player"),
                inst as u16
            ))
            .await;
            return false;
        }
        true
    }

    pub async fn verify_zone_instance(&self, zone: u32, inst: u32) -> bool {
        !self
            .rows(&format!(
                "SELECT id FROM {} WHERE id = {} AND zone = {}",
                self.t("instance_list"),
                inst as u16,
                zone
            ))
            .await
            .is_empty()
    }

    /// GroupIdRepository::DeleteWhere for a fresh login: the character's `group_id` rows
    pub async fn delete_group_id_rows(&self, char_id: u32, name: &str) {
        self.delete_where::<eq_db_repos::tables::group_id::GroupId>(&format!(
            "`character_id` = {} AND `name` = '{}'",
            char_id,
            escape(name)
        ))
        .await;
    }

    /// GetGroupID + GetGroupLeaderForLogin: the leader's name when the character is grouped
    /// `Database::GetGroupLeaderForLogin`
    pub async fn group_leader_for_login(&self, name: &str) -> Option<String> {
        let rows = self
            .rows(&format!(
                "SELECT group_id FROM {} WHERE {}",
                self.t("group_id"),
                Self::by_name(name)
            ))
            .await;
        let gid = rows.first().map_or(0, |r| Cells(r).u32(0, 0));
        if gid == 0 {
            return None;
        }
        let l = self
            .rows(&format!(
                "SELECT gid, leadername FROM {} WHERE gid = {gid}",
                self.t("group_leaders")
            ))
            .await;
        let leader = l
            .first()
            .filter(|r| Cells(r).u32(0, 0) != 0)
            .map(|r| Cells(r).string(1, ""))
            .unwrap_or_default();
        (!leader.is_empty()).then_some(leader)
    }

    /// SharedDatabase::SetMailKey
    pub async fn set_mail_key(&self, char_id: u32, ip: u32, key: i32, ip_verify: bool) {
        let k = if ip_verify {
            format!("{:08X}{:08X}", ip, key as u32)
        } else {
            format!("{:08X}", key as u32)
        };
        self.exec(&format!(
            "UPDATE {} SET mailkey = '{}' WHERE id = '{}'",
            self.t("character_data"),
            k,
            char_id as i32
        ))
        .await;
    }

    /// The EnterWorld character lookup (`name` = '...' LIMIT 1)
    pub async fn character_by_name(&self, name: &str) -> Option<CharacterData> {
        let l: Vec<CharacterData> = self
            .get_where(&format!("`name` = '{}' LIMIT 1", escape(name)))
            .await;
        l.into_iter().next()
    }

    /// The EnterWorld roster: (name, level, last_login)
    pub async fn account_roster(&self, account_id: u32, limit: usize) -> Vec<(String, i32, i32)> {
        self.rows(&format!(
            "SELECT `id`, `name`, `level`, `last_login` FROM {} WHERE `account_id` = {} ORDER BY `name` LIMIT {}",
            self.t("character_data"),
            account_id,
            limit
        ))
        .await
        .iter()
        .map(|r| {
            let c = Cells(r);
            (c.string(1, ""), c.i32(2, 0), c.i32(3, 0))
        })
        .collect()
    }
}

/// DatabaseSchema::GetCharacterTables (table, character id column). Hard delete clears each by the
/// character id. Fixed vs C++: the C++ list also clears `guilds` by guild id and `instance_list_player`
/// by instance id, which deletes an unrelated guild and other players' instance rows whose id equals
/// the character id. `guilds` is left out (membership goes with `guild_members`) and
/// `instance_list_player` is cleared by its character column.
pub const CHARACTER_TABLES: &[(&str, &str)] = &[
    ("adventure_stats", "player_id"),
    ("char_recipe_list", "char_id"),
    ("character_activities", "charid"),
    ("character_alt_currency", "char_id"),
    ("character_alternate_abilities", "id"),
    ("character_auras", "id"),
    ("character_bandolier", "id"),
    ("character_bind", "id"),
    ("character_buffs", "character_id"),
    ("character_corpses", "id"),
    ("character_currency", "id"),
    ("character_data", "id"),
    ("character_disciplines", "id"),
    ("character_enabledtasks", "charid"),
    ("character_expedition_lockouts", "character_id"),
    ("character_exp_modifiers", "character_id"),
    ("character_evolving_items", "character_id"),
    ("character_inspect_messages", "id"),
    ("character_instance_safereturns", "character_id"),
    ("character_item_recast", "id"),
    ("character_languages", "id"),
    ("character_leadership_abilities", "id"),
    ("character_material", "id"),
    ("character_memmed_spells", "id"),
    ("character_parcels", "char_id"),
    ("character_parcels_containers", "id"),
    ("character_pet_buffs", "char_id"),
    ("character_pet_info", "char_id"),
    ("character_pet_inventory", "char_id"),
    ("character_pet_name", "character_id"),
    ("character_peqzone_flags", "id"),
    ("character_potionbelt", "id"),
    ("character_skills", "id"),
    ("character_spells", "id"),
    ("character_stats_record", "character_id"),
    ("character_task_timers", "character_id"),
    ("character_tasks", "charid"),
    ("character_tribute", "character_id"),
    ("completed_tasks", "charid"),
    ("data_buckets", "character_id"),
    ("faction_values", "char_id"),
    ("friends", "charid"),
    ("guild_members", "char_id"),
    ("instance_list_player", "charid"),
    ("inventory", "character_id"),
    ("inventory_snapshots", "charid"),
    ("keyring", "char_id"),
    ("mail", "charid"),
    ("player_titlesets", "char_id"),
    ("quest_globals", "charid"),
    ("timers", "char_id"),
    ("trader", "char_id"),
    ("zone_flags", "charID"),
];

#[cfg(test)]
mod delete_tables_tests {
    use super::CHARACTER_TABLES;

    #[test]
    fn hard_delete_never_clears_rows_keyed_by_another_id() {
        // a character delete must not remove a guild or another player's instance rows
        assert!(!CHARACTER_TABLES.iter().any(|(t, _)| *t == "guilds"));
        assert!(CHARACTER_TABLES.contains(&("instance_list_player", "charid")));
        // upstream's GetCharacterTables has none of these
        for t in [
            "character_aa_disabled",
            "character_dynamic_aa_timers",
            "character_pet_command_states",
        ] {
            assert!(!CHARACTER_TABLES.iter().any(|(n, _)| *n == t), "{t}");
        }
    }
}

#[cfg(test)]
mod delete_failure_tests {
    use mysql_async::prelude::Queryable;

    /// A delete that fails part way leaves the whole character (and a purge of instances, which
    /// uses the same transaction, leaves everything too).
    #[tokio::test]
    async fn a_character_delete_that_fails_removes_nothing() {
        let Some(dir) = std::env::var("EQEMU_SERVER_DIR").ok() else {
            return;
        };
        let opts =
            eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json")).unwrap();
        let pool = mysql_async::Pool::new(opts);
        let Ok(mut c) = pool.get_conn().await else {
            eq_db_repos::conn::database_unreachable("the character delete test");
        };
        let p = format!("zz_rustworld_del{}_", std::process::id());
        for t in ["character_data", "inventory"] {
            c.query_drop(format!("DROP TABLE IF EXISTS {p}{t}"))
                .await
                .unwrap();
            c.query_drop(format!("CREATE TABLE {p}{t} LIKE {t}"))
                .await
                .unwrap();
        }
        c.query_drop(format!(
            "INSERT INTO {p}character_data (id, account_id, name) VALUES (7, 1, 'Zzdel')"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {p}inventory (character_id, slot_id, item_id) VALUES (7, 23, 1001)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "ALTER TABLE {p}inventory RENAME COLUMN character_id TO gone"
        ))
        .await
        .unwrap();
        let db = crate::db::Db::with_scratch_prefix(pool.clone(), &p);
        let mut rules = crate::rules::Rules::default();
        rules.set("Character:SoftDeletes", "false", false);
        // (the other tables do not exist under this prefix: they hold nothing)
        let deleted = db.delete_character("Zzdel", &rules, &[]).await;
        let left: Option<i64> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}character_data"))
            .await
            .unwrap();
        for t in ["character_data", "inventory"] {
            c.query_drop(format!("DROP TABLE {p}{t}")).await.unwrap();
        }
        assert!(!deleted);
        assert_eq!(left, Some(1));
    }
}
