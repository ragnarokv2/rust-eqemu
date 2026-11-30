//! tasks_repository.h, task_activities_repository.h,
//! character_tasks_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::character_tasks::CharacterTasks;
use crate::tables::task_activities::TaskActivities;
use crate::tables::tasks::Tasks;
use crate::{Cells, Entity, Repo};

impl Repo<Tasks> {
    pub fn get_enabled_tasks_sql(&self) -> String {
        format!(
            "SELECT {} FROM {} WHERE `enabled` = 1 ORDER BY `id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_enabled_tasks(&self, db: &mut impl Queryable) -> R<Vec<Tasks>> {
        let rows = query_raw(db, &self.get_enabled_tasks_sql()).await?;
        Ok(rows.iter().map(|r| Tasks::from_row(&Cells(r))).collect())
    }

    pub fn get_task_by_id_sql(&self, task_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `id` = {task_id} LIMIT 1",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_task_by_id(&self, db: &mut impl Queryable, task_id: u32) -> R<Option<Tasks>> {
        let rows = query_raw(db, &self.get_task_by_id_sql(task_id)).await?;
        Ok(rows.first().map(|r| Tasks::from_row(&Cells(r))))
    }
}

impl Repo<TaskActivities> {
    pub fn get_activities_by_task_id_sql(&self, task_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `taskid` = {task_id} ORDER BY `step` ASC, `activityid` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_activities_by_task_id(
        &self,
        db: &mut impl Queryable,
        task_id: u32,
    ) -> R<Vec<TaskActivities>> {
        let rows = query_raw(db, &self.get_activities_by_task_id_sql(task_id)).await?;
        Ok(rows
            .iter()
            .map(|r| TaskActivities::from_row(&Cells(r)))
            .collect())
    }

    pub fn activities_by_task_ids_sql(&self, task_ids: &[u32]) -> Option<String> {
        if task_ids.is_empty() {
            return None;
        }
        let joined = task_ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        Some(format!(
            "SELECT {} FROM {} WHERE `taskid` IN ({joined}) ORDER BY `taskid` ASC, `step` ASC, `activityid` ASC",
            self.columns_raw(),
            self.table_name()
        ))
    }

    pub async fn get_activities_by_task_ids(
        &self,
        db: &mut impl Queryable,
        task_ids: &[u32],
    ) -> R<Vec<TaskActivities>> {
        let Some(sql) = self.activities_by_task_ids_sql(task_ids) else {
            return Ok(Vec::new());
        };
        let rows = query_raw(db, &sql).await?;
        Ok(rows
            .iter()
            .map(|r| TaskActivities::from_row(&Cells(r)))
            .collect())
    }
}

impl Repo<CharacterTasks> {
    pub fn get_character_tasks_sql(&self, character_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `charid` = {character_id} ORDER BY `acceptedtime` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_character_tasks(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<Vec<CharacterTasks>> {
        let rows = query_raw(db, &self.get_character_tasks_sql(character_id)).await?;
        Ok(rows
            .iter()
            .map(|r| CharacterTasks::from_row(&Cells(r)))
            .collect())
    }

    pub fn delete_character_tasks_sql(&self, character_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `charid` = {character_id}",
            self.table_name()
        )
    }

    pub async fn delete_character_tasks(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<u64> {
        query_affected(db, &self.delete_character_tasks_sql(character_id)).await
    }

    pub fn delete_character_tasks_by_ids_sql(
        &self,
        character_id: u32,
        task_ids: &[u32],
    ) -> Option<String> {
        if task_ids.is_empty() {
            return None;
        }
        let joined = task_ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        Some(format!(
            "DELETE FROM {} WHERE `charid` = {character_id} AND `taskid` IN ({joined})",
            self.table_name()
        ))
    }

    pub async fn delete_character_tasks_by_ids(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        task_ids: &[u32],
    ) -> R<u64> {
        let Some(sql) = self.delete_character_tasks_by_ids_sql(character_id, task_ids) else {
            return Ok(0);
        };
        query_affected(db, &sql).await
    }
}
