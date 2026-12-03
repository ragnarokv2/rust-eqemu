//! `Database::CopyCharacter` (common/database.cpp): every row of the character tables, re-keyed to a
//! new character id, in one transaction. The zone's `#copycharacter` and the world's
//! `character:copy-character` run it.

use crate::repo::query_raw;

/// DatabaseSchema::GetCharacterTables (table, character id column) without `guilds`, which Database::CopyCharacter
/// skips; `instance_list_player` is keyed by its character column (the world's hard delete uses the same list)
pub const CHARACTER_TABLES: &[(&str, &str)] = &[
    ("adventure_stats", "player_id"),
    ("char_recipe_list", "char_id"),
    ("character_aa_disabled", "character_id"),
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
    ("character_dynamic_aa_timers", "character_id"),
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
    ("character_pet_command_states", "character_id"),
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

/// tables whose `id` column is an auto increment of its own, zeroed in the copy
const ZERO_ID_TABLES: &[&str] = &[
    "keyring",
    "data_buckets",
    "character_evolving_items",
    "character_instance_safereturns",
    "character_expedition_lockouts",
    "character_instance_lockouts",
    "character_parcels",
    "character_tribute",
    "player_titlesets",
];

/// Copies `src` to a new character `dst` on account `acct`; the rows copied per table on success,
/// the message to log on failure. A table prefix is for tests that point every table at a copy.
/// Fixed vs C++: a NULL column is copied as NULL (upstream writes the text 'null', which a strict
/// SQL mode refuses for every live character's `deleted_at`).
pub async fn copy_character(
    c: &mut mysql_async::Conn,
    prefix: &str,
    src: &str,
    dst: &str,
    acct: &str,
) -> Result<Vec<(&'static str, usize)>, String> {
    let esc = crate::escape;
    let first = |rows: Vec<mysql_async::Row>| -> Option<i64> {
        let v: mysql_async::Value = rows.into_iter().next()?.get(0)?;
        match v {
            mysql_async::Value::Bytes(b) => {
                Some(crate::latin1_decode(&b).trim().parse().unwrap_or(0))
            }
            mysql_async::Value::Int(i) => Some(i),
            mysql_async::Value::UInt(u) => Some(u as i64),
            _ => None,
        }
    };
    let e = |x: mysql_async::Error| x.to_string();
    let ch = format!("{prefix}character_data");
    let source_id = first(
        query_raw(
            c,
            &format!(
                "SELECT id FROM `{ch}` WHERE `name` = '{}' AND `deleted_at` IS NULL LIMIT 1",
                esc(src)
            ),
        )
        .await
        .map_err(e)?,
    )
    .ok_or_else(|| format!("No character found with name [{src}]"))?;
    let account_id = first(
        query_raw(
            c,
            &format!(
                "SELECT id FROM `{prefix}account` WHERE `name` = '{}' LIMIT 1",
                esc(acct)
            ),
        )
        .await
        .map_err(e)?,
    )
    .ok_or_else(|| format!("No account found with name [{acct}]"))?;
    let new_id = first(
        query_raw(c, &format!("SELECT COALESCE(MAX(id), 0) FROM `{ch}`"))
            .await
            .map_err(e)?,
    )
    .unwrap_or(0)
        + 1;
    let exists = !query_raw(
        c,
        &format!(
            "SELECT id FROM `{ch}` WHERE `name` = '{}' AND `deleted_at` IS NULL LIMIT 1",
            esc(dst)
        ),
    )
    .await
    .map_err(e)?
    .is_empty();
    if exists {
        return Err(format!("Character [{dst}] already exists"));
    }
    match copy_tables(prefix, c, source_id, new_id, account_id, dst).await {
        Ok(v) => Ok(v),
        Err(m) => {
            let _ = query_raw(c, "ROLLBACK").await;
            Err(format!("Transaction failed [{m}] rolling back"))
        }
    }
}

async fn copy_tables(
    prefix: &str,
    c: &mut mysql_async::Conn,
    source_id: i64,
    new_id: i64,
    account_id: i64,
    dst: &str,
) -> Result<Vec<(&'static str, usize)>, String> {
    let esc = crate::escape;
    let e = |x: mysql_async::Error| x.to_string();
    query_raw(c, "START TRANSACTION").await.map_err(e)?;
    let mut done = vec![];
    for (table, id_col) in CHARACTER_TABLES {
        let t = format!("{prefix}{table}");
        let cols: Vec<String> = query_raw(c, &format!("SHOW COLUMNS FROM `{t}`"))
            .await
            .map_err(e)?
            .into_iter()
            .map(|r| r.unwrap().remove(0))
            .map(|v| match v {
                mysql_async::Value::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
                _ => String::new(),
            })
            .collect();
        let list = cols
            .iter()
            .map(|c| format!("`{c}`"))
            .collect::<Vec<_>>()
            .join(",");
        let rows = query_raw(
            c,
            &format!("SELECT {list} FROM `{t}` WHERE `{id_col}` = {source_id}"),
        )
        .await
        .map_err(e)?;
        let mut values = vec![];
        for row in rows {
            let cells = row.unwrap();
            let mut out = vec![];
            for (i, v) in cells.into_iter().enumerate() {
                let col = cols[i].as_str();
                let mut text = match v {
                    mysql_async::Value::NULL => None,
                    mysql_async::Value::Bytes(b) => Some(crate::latin1_decode(&b)),
                    other => Some(other.as_sql(true).trim_matches('\'').to_string()),
                };
                // fixed vs C++: `mail.msgid` is an auto increment too, a copy of a character with mail failed on its key
                if (col == "id" && ZERO_ID_TABLES.contains(table))
                    || (col == "msgid" && *table == "mail")
                {
                    text = Some("0".into());
                }
                if col == *id_col {
                    text = Some(new_id.to_string());
                }
                if col == "name" && *table == "character_data" {
                    text = Some(dst.to_string());
                }
                if col == "account_id" && *table == "character_data" {
                    text = Some(account_id.to_string());
                }
                out.push(text.map_or("NULL".to_string(), |s| format!("'{}'", esc(&s))));
            }
            values.push(format!("({})", out.join(",")));
        }
        if values.is_empty() {
            continue;
        }
        query_raw(c, &format!("DELETE FROM `{t}` WHERE `{id_col}` = {new_id}"))
            .await
            .map_err(e)?;
        query_raw(
            c,
            &format!("INSERT INTO `{t}` ({list}) VALUES {}", values.join(",")),
        )
        .await
        .map_err(e)?;
        done.push((*table, values.len()));
    }
    query_raw(c, "COMMIT").await.map_err(e)?;
    Ok(done)
}
