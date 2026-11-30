//! group_id_repository.h, group_leaders_repository.h, raid_details_repository.h,
//! raid_members_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, exec, query_affected, text};
use crate::tables::group_id::GroupId;
use crate::tables::group_leaders::GroupLeaders;
use crate::tables::raid_details::RaidDetails;
use crate::tables::raid_members::RaidMembers;
use crate::{Entity, Repo, Stmt};

fn clear_sql<T: Entity>(repo: &Repo<T>) -> String {
    format!("DELETE FROM `{}`", repo.table_name())
}

impl Repo<GroupId> {
    pub async fn clear_all_groups(&self, db: &mut impl Queryable) -> R<()> {
        query_affected(db, &clear_sql(self)).await?;
        Ok(())
    }
}

impl Repo<GroupLeaders> {
    pub async fn clear_all_group_leaders(&self, db: &mut impl Queryable) -> R<()> {
        query_affected(db, &clear_sql(self)).await?;
        Ok(())
    }

    /// Database::Encode mutates the caller's AA bytes only when the group exists.
    pub async fn update_leadership_aa(
        &self,
        db: &mut impl Queryable,
        aa: &mut [u8],
        group_id: u32,
    ) -> R<u64> {
        let Some(leader) = self
            .get_where(db, &format!("gid = '{group_id}' LIMIT 1"))
            .await?
            .into_iter()
            .next()
        else {
            return Ok(0);
        };

        for byte in &mut *aa {
            *byte = byte.wrapping_add(b'0');
        }
        let stmt = Stmt {
            sql: format!(
                "UPDATE {} SET leadershipaa = ? WHERE gid = ?",
                self.table_name()
            ),
            params: vec![aa.to_vec().into(), leader.gid.into()],
        };
        Ok(exec(db, stmt).await?.0)
    }
}

impl Repo<RaidDetails> {
    pub fn raid_marked_npc_sql(
        &self,
        raid_id: i32,
        entity_id: u32,
        zone_id: u32,
        instance_id: u32,
        slot: u32,
    ) -> String {
        format!(
            "UPDATE `{}` SET `marked_npc_{slot}_entity_id` = '{entity_id}',`marked_npc_{slot}_zone_id` = '{zone_id}',`marked_npc_{slot}_instance_id` = '{instance_id}' WHERE raidid = '{raid_id}';",
            self.table_name()
        )
    }

    pub async fn update_raid_marked_npc(
        &self,
        db: &mut impl Queryable,
        raid_id: i32,
        entity_id: u32,
        zone_id: u32,
        instance_id: u32,
        slot: u32,
    ) -> R<u64> {
        query_affected(
            db,
            &self.raid_marked_npc_sql(raid_id, entity_id, zone_id, instance_id, slot),
        )
        .await
    }

    pub async fn clear_all_raid_details(&self, db: &mut impl Queryable) -> R<()> {
        query_affected(db, &clear_sql(self)).await?;
        Ok(())
    }
}

impl Repo<RaidMembers> {
    pub fn raid_note_stmt(&self, raid_id: i32, note: &str, character_name: &str) -> Stmt {
        Stmt {
            sql: format!(
                "UPDATE `{}` SET `note` = ? WHERE raidid = '{raid_id}' AND name = ?;",
                self.table_name()
            ),
            params: vec![text(note), text(character_name)],
        }
    }

    pub async fn update_raid_note(
        &self,
        db: &mut impl Queryable,
        raid_id: i32,
        note: &str,
        character_name: &str,
    ) -> R<u64> {
        Ok(exec(db, self.raid_note_stmt(raid_id, note, character_name))
            .await?
            .0)
    }

    async fn update_raid_flag(
        &self,
        db: &mut impl Queryable,
        raid_id: i32,
        character_name: &str,
        column: &str,
        value: u8,
    ) -> R<u64> {
        let stmt = Stmt {
            sql: format!(
                "UPDATE `{}` SET `{column}` = '{value}' WHERE raidid = '{raid_id}' AND `name` = ?;",
                self.table_name()
            ),
            params: vec![text(character_name)],
        };
        Ok(exec(db, stmt).await?.0)
    }

    pub async fn update_raid_assister(
        &self,
        db: &mut impl Queryable,
        raid_id: i32,
        character_name: &str,
        value: u8,
    ) -> R<u64> {
        self.update_raid_flag(db, raid_id, character_name, "is_assister", value)
            .await
    }

    pub async fn update_raid_marker(
        &self,
        db: &mut impl Queryable,
        raid_id: i32,
        character_name: &str,
        value: u8,
    ) -> R<u64> {
        self.update_raid_flag(db, raid_id, character_name, "is_marker", value)
            .await
    }

    pub async fn clear_all_raids(&self, db: &mut impl Queryable) -> R<()> {
        query_affected(db, &clear_sql(self)).await?;
        Ok(())
    }
}
