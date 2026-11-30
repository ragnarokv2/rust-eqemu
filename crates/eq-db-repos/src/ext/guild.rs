//! guilds_repository.h, guild_members_repository.h, guild_permissions_repository.h,
//! guild_ranks_repository.h, guild_tributes_repository.h

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use mysql_async::prelude::Queryable;

use crate::repo::{R, exec, query_affected, query_raw, text};
use crate::tables::character_data::CharacterData;
use crate::tables::guild_members::GuildMembers;
use crate::tables::guild_permissions::GuildPermissions;
use crate::tables::guild_ranks::GuildRanks;
use crate::tables::guild_tributes::GuildTributes;
use crate::tables::guilds::Guilds;
use crate::{Cells, Repo, Stmt};

// RoF2::constants::MAX_GUILD_ID in upstream common/patches/rof2_limits.h.
const MAX_GUILD_ID: u32 = 50_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildMemberWithTributeOn {
    pub char_id: i32,
    pub guild_id: u32,
    pub tribute_enable: u8,
    pub char_name: String,
    pub char_level: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuildMembershipStats {
    pub leaders: u32,
    pub senior_officers: u32,
    pub officers: u32,
    pub senior_members: u32,
    pub members: u32,
    pub junior_members: u32,
    pub initiates: u32,
    pub recruits: u32,
    pub tribute_enabled: u32,
}

impl Repo<Guilds> {
    pub async fn update_favor(&self, db: &mut impl Queryable, guild_id: u32, favor: u32) -> R<u64> {
        let stmt = Stmt {
            sql: format!("UPDATE {} SET favor = ? WHERE id = ?", self.table_name()),
            params: vec![favor.into(), guild_id.into()],
        };
        Ok(exec(db, stmt).await?.0)
    }
}

impl Repo<GuildMembers> {
    async fn update_member(
        &self,
        db: &mut impl Queryable,
        assignments: &str,
        predicate: &str,
        params: Vec<mysql_async::Value>,
    ) -> R<u64> {
        let stmt = Stmt {
            sql: format!(
                "UPDATE {} SET {assignments} WHERE {predicate}",
                self.table_name()
            ),
            params,
        };
        Ok(exec(db, stmt).await?.0)
    }

    pub async fn update_member_rank(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        rank: u32,
    ) -> R<u64> {
        self.update_member(
            db,
            "`rank` = ?",
            "char_id = ?",
            vec![(rank as u8).into(), char_id.into()],
        )
        .await
    }

    pub async fn update_enabled(
        &self,
        db: &mut impl Queryable,
        guild_id: u32,
        char_id: u32,
        enabled: u32,
    ) -> R<u64> {
        self.update_member(
            db,
            "tribute_enable = ?",
            "char_id = ? AND guild_id = ?",
            vec![
                u8::from(enabled != 0).into(),
                char_id.into(),
                guild_id.into(),
            ],
        )
        .await
    }

    pub fn members_with_tribute_on_sql(
        &self,
        characters: &Repo<CharacterData>,
        guild_id: u32,
    ) -> String {
        format!(
            "SELECT gm.char_id, gm.guild_id, gm.tribute_enable, cd.`name`, cd.`level`, cd.deleted_at \
             FROM {} gm JOIN {} cd ON cd.id = gm.char_id \
             WHERE ISNULL(cd.deleted_at) AND gm.tribute_enable = 1 AND gm.guild_id = '{guild_id}';",
            self.table_name(),
            characters.table_name()
        )
    }

    pub async fn get_members_with_tribute_on(
        &self,
        db: &mut impl Queryable,
        characters: &Repo<CharacterData>,
        guild_id: u32,
    ) -> R<Vec<GuildMemberWithTributeOn>> {
        Ok(
            query_raw(db, &self.members_with_tribute_on_sql(characters, guild_id))
                .await?
                .iter()
                .map(|row| {
                    let c = Cells(row);
                    GuildMemberWithTributeOn {
                        char_id: c.i32(0, 0),
                        guild_id: c.u32(1, 0),
                        tribute_enable: c.u8(2, 0),
                        char_name: c.string(3, ""),
                        char_level: c.u32(4, 0),
                    }
                })
                .collect(),
        )
    }

    pub async fn update_favor(
        &self,
        db: &mut impl Queryable,
        guild_id: u32,
        char_id: u32,
        favor: u32,
    ) -> R<u64> {
        let last_tribute = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as u32;
        self.update_member(
            db,
            "total_tribute = ?, last_tribute = ?",
            "char_id = ? AND guild_id = ?",
            vec![
                favor.into(),
                last_tribute.into(),
                char_id.into(),
                guild_id.into(),
            ],
        )
        .await
    }

    pub async fn update_online(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        status: bool,
    ) -> R<u64> {
        self.update_member(
            db,
            "online = ?",
            "char_id = ?",
            vec![u8::from(status).into(), char_id.into()],
        )
        .await
    }

    pub async fn update_note(&self, db: &mut impl Queryable, char_id: u32, note: &str) -> R<u64> {
        self.update_member(
            db,
            "public_note = ?",
            "char_id = ?",
            vec![text(note), char_id.into()],
        )
        .await
    }

    pub fn guild_membership_stats_sql(&self, guild_id: u32) -> String {
        let ranks: Vec<_> = (1..=8)
            .map(|n| format!("SUM(CASE WHEN gm.`rank` = {n} THEN 1 ELSE 0 END) AS RANK{n}"))
            .collect();
        format!(
            "SELECT {}, SUM(CASE WHEN gm.tribute_enable = 1 THEN 1 ELSE 0 END) AS TRIBUTE FROM {} gm WHERE gm.guild_id = '{guild_id}';",
            ranks.join(", "),
            self.table_name()
        )
    }

    pub async fn get_guild_membership_stats(
        &self,
        db: &mut impl Queryable,
        guild_id: u32,
    ) -> R<GuildMembershipStats> {
        let rows = query_raw(db, &self.guild_membership_stats_sql(guild_id)).await?;
        let Some(row) = rows.first() else {
            return Ok(GuildMembershipStats::default());
        };
        // SUM returns NULL for an empty guild. C++ constructs a string from the null pointer.
        let count = |i| super::to_uint(&super::cell(row, i));
        Ok(GuildMembershipStats {
            leaders: count(0),
            senior_officers: count(1),
            officers: count(2),
            senior_members: count(3),
            members: count(4),
            junior_members: count(5),
            initiates: count(6),
            recruits: count(7),
            tribute_enabled: count(8),
        })
    }

    pub async fn update_banker_flag(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        status: bool,
    ) -> R<u64> {
        self.update_member(
            db,
            "banker = ?",
            "char_id = ?",
            vec![u8::from(status).into(), char_id.into()],
        )
        .await
    }

    pub async fn update_alt_flag(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        status: bool,
    ) -> R<u64> {
        self.update_member(
            db,
            "alt = ?",
            "char_id = ?",
            vec![u8::from(status).into(), char_id.into()],
        )
        .await
    }

    pub async fn clear_online_status(&self, db: &mut impl Queryable) -> R<()> {
        query_affected(
            db,
            &format!(
                "UPDATE {} SET `online` = 0 WHERE `online` = 1;",
                self.table_name()
            ),
        )
        .await?;
        Ok(())
    }
}

impl Repo<GuildPermissions> {
    pub async fn load_all(&self, db: &mut impl Queryable) -> R<BTreeMap<String, GuildPermissions>> {
        let mut entries = BTreeMap::new();
        for permission in self
            .get_where(db, &format!("`guild_id` < {MAX_GUILD_ID}"))
            .await?
        {
            entries
                .entry(format!("{}-{}", permission.guild_id, permission.perm_id))
                .or_insert(permission);
        }
        Ok(entries)
    }
}

impl Repo<GuildRanks> {
    pub fn update_title_stmt(&self, guild_id: u32, rank: u32, title: &str) -> Stmt {
        Stmt {
            sql: format!(
                "UPDATE {} SET title = ? WHERE guild_id = '{guild_id}' AND `rank` = '{rank}'",
                self.table_name()
            ),
            params: vec![text(title)],
        }
    }

    pub async fn update_title(
        &self,
        db: &mut impl Queryable,
        guild_id: u32,
        rank: u32,
        title: &str,
    ) -> R<u64> {
        let changed = exec(db, self.update_title_stmt(guild_id, rank, title))
            .await?
            .0;
        if changed != 0 {
            return Ok(1);
        }

        // C++ returns 1 for an existing rank even if its title was already set.
        Ok(u64::from(
            !self
                .get_where(
                    db,
                    &format!("guild_id = '{guild_id}' AND `rank` = '{rank}'"),
                )
                .await?
                .is_empty(),
        ))
    }

    pub async fn load_all(&self, db: &mut impl Queryable) -> R<BTreeMap<String, String>> {
        let mut entries = BTreeMap::new();
        for rank in self
            .get_where(db, &format!("`guild_id` < {MAX_GUILD_ID}"))
            .await?
        {
            entries
                .entry(format!("{}-{}", rank.guild_id, rank.rank_))
                .or_insert(rank.title);
        }
        Ok(entries)
    }
}

impl Repo<GuildTributes> {
    pub async fn update_enabled(
        &self,
        db: &mut impl Queryable,
        guild_id: u32,
        enabled: u32,
    ) -> R<u64> {
        query_affected(
            db,
            &format!(
                "UPDATE {} SET `enabled` = '{enabled}' WHERE `guild_id` = {guild_id}",
                self.table_name()
            ),
        )
        .await
    }

    pub async fn update_time_remaining(
        &self,
        db: &mut impl Queryable,
        guild_id: u32,
        time_remaining: u32,
    ) -> R<u64> {
        query_affected(
            db,
            &format!(
                "UPDATE {} SET `time_remaining` = '{time_remaining}' WHERE `guild_id` = {guild_id}",
                self.table_name()
            ),
        )
        .await
    }
}
