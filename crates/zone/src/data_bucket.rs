//! Data buckets (common/data_bucket.cpp) and quest globals (the `quest_globals` table) for the
//! scripts. The calls come from the quest engine thread and are answered at once.
//!
//! shortcut: upstream keeps an in-memory cache of the buckets in front of the table; every call
//! here reads and writes the table, which gives the same answers (the cache only saves queries).

use eq_quest_lua::{BucketScope, DataCall};
use serde_json::{Map, Value};

use crate::db::{Db, cell};

const NESTED: char = '.';

/// Strings::TimeToSeconds: "30s", "5m", "2h", "1d", "1y", "f" (0 = never)
fn time_to_seconds(s: &str) -> i64 {
    let s = s.to_lowercase();
    if s.is_empty() || s == "f" {
        return 0;
    }
    let n: i64 = s
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    if s.contains('s') {
        n
    } else if s.contains('m') {
        n * 60
    } else if s.contains('h') {
        n * 3600
    } else if s.contains('d') {
        n * 86400
    } else if s.contains('y') {
        n * 31_556_926
    } else {
        0
    }
}

/// The expiry of SetData: seconds from now, or a time string when it starts or ends with a letter
fn expires_unix(expires: &str, now: i64) -> i64 {
    if expires.is_empty() {
        return 0;
    }
    let first = expires.chars().next().unwrap_or('0');
    let last = expires.chars().last().unwrap_or('0');
    if first.is_alphabetic() || last.is_alphabetic() {
        now + time_to_seconds(expires)
    } else {
        now + i64::from(crate::strings::to_int(expires))
    }
}

/// Mob::QGVarDuration: seconds, None = forever ("F")
fn qg_duration(fmt: &str) -> Option<i64> {
    let mut chars = fmt.chars();
    let Some(kind) = chars.next() else {
        return Some(0);
    };
    let val = i64::from(crate::strings::to_int(chars.as_str()));
    match kind.to_ascii_lowercase() {
        'f' => None,
        'y' => Some(val * 31_556_926),
        'd' => Some(val * 86400),
        'h' => Some(val * 3600),
        'm' => Some(val * 60),
        's' => Some(val),
        _ => Some(0),
    }
}

/// `DataCall::GlobalsAll`'s answer: `name\0value\0...`
fn globals_reply(rows: impl Iterator<Item = (String, String)>) -> String {
    let mut out = String::new();
    for (k, v) in rows {
        if !out.is_empty() {
            out.push('\0');
        }
        out.push_str(&k);
        out.push('\0');
        out.push_str(&v);
    }
    out
}

/// SetData of a nested key ("a.b.c"): the parent's JSON with the value set; None when the key is an
/// object or an array already (it is not overwritten)
pub(crate) fn nested_set(existing: &str, path: &[&str], value: &str) -> Option<String> {
    fn put(node: &mut Value, path: &[&str], value: &str) -> Option<()> {
        let obj = node.as_object_mut()?;
        let (first, rest) = path.split_first()?;
        if rest.is_empty() {
            if obj
                .get(*first)
                .is_some_and(|v| v.is_object() || v.is_array())
            {
                return None;
            }
            obj.insert((*first).to_string(), Value::String(value.to_string()));
            return Some(());
        }
        let e = obj
            .entry((*first).to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !e.is_object() {
            *e = Value::Object(Map::new());
        }
        put(e, rest, value)
    }
    let mut root = serde_json::from_str::<Value>(existing)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Map::new()));
    put(&mut root, path, value)?;
    Some(root.to_string())
}

/// GetData of a nested key: the string (or the JSON text of anything else)
pub(crate) fn nested_get(json: &str, path: &[&str]) -> Option<String> {
    let mut cur = serde_json::from_str::<Value>(json).ok()?;
    for part in path {
        cur = cur.get(*part)?.clone();
    }
    Some(match cur {
        Value::String(s) => s,
        v => v.to_string(),
    })
}

/// DeleteData of a nested key: the parent's JSON without it (None when it is not there)
pub(crate) fn nested_delete(json: &str, path: &[&str]) -> Option<String> {
    let mut root = serde_json::from_str::<Value>(json).ok()?;
    let (last, parents) = path.split_last()?;
    let mut cur = &mut root;
    for part in parents {
        cur = cur.get_mut(*part)?;
    }
    cur.as_object_mut()?.remove(*last)?;
    Some(root.to_string())
}

/// DataBucket::GetScopedDbFilters
fn filters(s: &BucketScope) -> String {
    let eq = |col: &str, v: u32| {
        if v > 0 {
            format!("{col} = {v}")
        } else {
            format!("{col} = 0")
        }
    };
    let zone = if s.zone_id > 0 {
        format!(
            "zone_id = {} AND instance_id = {}",
            s.zone_id, s.instance_id
        )
    } else {
        "zone_id = 0 AND instance_id = 0".to_string()
    };
    format!(
        "{} AND {} AND {} AND {} AND {zone}",
        eq("character_id", s.character_id),
        eq("account_id", s.account_id),
        eq("npc_id", s.npc_id),
        eq("bot_id", s.bot_id),
    )
}

fn esc(s: &str) -> String {
    eq_db_repos::escape(s)
}

struct Row {
    id: u64,
    value: String,
    expires: i64,
}

/// `g_cached_saylinks`: (saylink table, phrase) to row id
fn saylink_cache() -> &'static std::sync::Mutex<std::collections::HashMap<(String, String), u32>> {
    static C: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<(String, String), u32>>,
    > = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

async fn find(db: &Db, scope: &BucketScope, top: &str) -> Option<Row> {
    let rows = db
        .raw(&format!(
            "SELECT id, `value`, expires FROM {} WHERE {} AND `key` = '{}' LIMIT 1",
            db.t("data_buckets"),
            filters(scope),
            esc(top)
        ))
        .await;
    let r = rows.first()?;
    Some(Row {
        id: cell(r, 0)?.parse().ok()?,
        value: cell(r, 1).unwrap_or_default(),
        expires: cell(r, 2).and_then(|v| v.parse().ok()).unwrap_or(0),
    })
}

fn now() -> i64 {
    crate::unix_now()
}

async fn bucket_delete(db: &Db, scope: &BucketScope, key: &str) -> bool {
    let parts: Vec<&str> = key.split(NESTED).collect();
    if parts.len() == 1 {
        // DataBucket::DeleteData returns DeleteWhere's rows affected as a bool: false when no row went
        let had_row = find(db, scope, key).await.is_some();
        return db
            .raw_ok(&format!(
                "DELETE FROM {} WHERE {} AND `key` = '{}'",
                db.t("data_buckets"),
                filters(scope),
                esc(key)
            ))
            .await
            .is_some()
            && had_row;
    }
    let Some(r) = find(db, scope, parts[0]).await else {
        return false;
    };
    let Some(json) = nested_delete(&r.value, &parts[1..]) else {
        return false;
    };
    db.raw_ok(&format!(
        "UPDATE {} SET `value` = '{}' WHERE id = {}",
        db.t("data_buckets"),
        esc(&json),
        r.id
    ))
    .await
    .is_some()
}

async fn bucket_get(db: &Db, scope: &BucketScope, key: &str) -> String {
    let parts: Vec<&str> = key.split(NESTED).collect();
    let Some(r) = find(db, scope, parts[0]).await else {
        return String::new();
    };
    if r.expires > 0 && r.expires < now() {
        bucket_delete(db, scope, parts[0]).await;
        return String::new();
    }
    if parts.len() > 1 {
        return nested_get(&r.value, &parts[1..]).unwrap_or_default();
    }
    r.value
}

/// `DataBucket::GetData` for the scope of a bot (`GetScopedBucketKeys` of a `Bot`: only `bot_id`): the value ("" for no
/// bucket); an expired bucket is deleted, a nested key (`a.b`) reads inside the JSON of the parent.
pub(crate) async fn bot_bucket_get(db: &Db, bot_id: u32, key: &str) -> String {
    let parts: Vec<&str> = key.split(NESTED).collect();
    let filter = format!(
        "character_id = 0 AND account_id = 0 AND npc_id = 0 AND bot_id = {bot_id} AND zone_id = 0 AND instance_id = 0"
    );
    let rows = db
        .raw(&format!(
            "SELECT id, `value`, expires FROM {} WHERE {filter} AND `key` = '{}' LIMIT 1",
            db.t("data_buckets"),
            esc(parts[0])
        ))
        .await;
    let Some(r) = rows.first() else {
        return String::new();
    };
    let value = cell(r, 1).unwrap_or_default();
    let expires: i64 = cell(r, 2).and_then(|v| v.parse().ok()).unwrap_or(0);
    if expires > 0 && expires < now() {
        db.raw_ok(&format!(
            "DELETE FROM {} WHERE {filter} AND `key` = '{}'",
            db.t("data_buckets"),
            esc(parts[0])
        ))
        .await;
        return String::new();
    }
    if parts.len() > 1 {
        return nested_get(&value, &parts[1..]).unwrap_or_default();
    }
    value
}

/// `DataBucket::GetDataExpires` (the unix time as text, "" for no bucket) and `GetDataRemaining` (the seconds
/// left, "0" for no bucket; a bucket that never expires reads as `0 - now`, as upstream does)
async fn bucket_expiry(db: &Db, scope: &BucketScope, key: &str, remaining: bool) -> String {
    let parts: Vec<&str> = key.split(NESTED).collect();
    let found = match find(db, scope, parts[0]).await {
        Some(r) if r.expires > 0 && r.expires < now() => {
            bucket_delete(db, scope, parts[0]).await;
            None
        }
        r => r,
    };
    match (found, remaining) {
        (Some(r), false) => r.expires.to_string(),
        (Some(r), true) => (r.expires - now()).to_string(),
        (None, false) => String::new(),
        (None, true) => "0".to_string(),
    }
}

async fn bucket_set(db: &Db, scope: &BucketScope, key: &str, value: &str, expires: &str) {
    let parts: Vec<&str> = key.split(NESTED).collect();
    let nested = parts.len() > 1;
    let existing = find(db, scope, parts[0]).await;
    // "Nested keys can't expire; set expiration on the parent key"
    let expires = if nested {
        0
    } else {
        expires_unix(expires, now())
    };
    let stored = if nested {
        let base = existing.as_ref().map_or("{}", |r| r.value.as_str());
        match nested_set(base, &parts[1..], value) {
            Some(j) => j,
            None => return,
        }
    } else {
        value.to_string()
    };
    let t = db.t("data_buckets");
    match existing {
        Some(r) => {
            db.raw(&format!(
                "UPDATE {t} SET `value` = '{}', expires = {expires} WHERE id = {}",
                esc(&stored),
                r.id
            ))
            .await;
        }
        None => {
            // the scope goes in as upstream does: character, else account, else npc, else zone
            let (cid, aid, nid, bid, zid, iid) = if scope.character_id > 0 {
                (scope.character_id, 0, 0, 0, 0, 0)
            } else if scope.account_id > 0 {
                (0, scope.account_id, 0, 0, 0, 0)
            } else if scope.npc_id > 0 {
                (0, 0, scope.npc_id, 0, 0, 0)
            } else if scope.bot_id > 0 {
                (0, 0, 0, scope.bot_id, 0, 0)
            } else if scope.zone_id > 0 {
                (0, 0, 0, 0, scope.zone_id, scope.instance_id)
            } else {
                (0, 0, 0, 0, 0, 0)
            };
            db.raw(&format!(
                "INSERT INTO {t} (`key`, `value`, expires, account_id, character_id, npc_id, bot_id, zone_id, instance_id) \
                 VALUES ('{}', '{}', {expires}, {aid}, {cid}, {nid}, {bid}, {zid}, {iid})",
                esc(parts[0]),
                esc(&stored)
            ))
            .await;
        }
    }
}

/// The account calls of a script for account `id` (`name`: the flag, "flag" and "value" joined by a unit separator, or the character name).
/// Flags are read from the table each time: the C++ keeps them in step with a per-client map.
async fn account_lookup(db: &Db, what: &str, account: u32, name: &str) -> Option<String> {
    let flags = db.t("account_flags");
    let one = |r: Vec<Vec<Option<Vec<u8>>>>| r.first().and_then(|r| cell(r, 0));
    match what {
        "acct_flag_get" => Some(
            one(db
                .raw(&format!(
                    "SELECT p_value FROM {flags} WHERE p_accid = {account} AND p_flag = '{}'",
                    esc(name)
                ))
                .await)
            .unwrap_or_default(),
        ),
        // the flag names, in the order of the map the C++ keeps (sorted by name)
        "acct_flags" => Some(
            db.raw(&format!(
                "SELECT p_flag FROM {flags} WHERE p_accid = {account} ORDER BY p_flag"
            ))
            .await
            .iter()
            .filter_map(|r| cell(r, 0))
            .collect::<Vec<_>>()
            .join("\u{1f}"),
        ),
        "acct_flag_set" => {
            let (flag, value) = name.split_once('\u{1f}')?;
            db.raw(&format!(
                "REPLACE INTO {flags} (p_accid, p_flag, p_value) VALUES ({account}, '{}', '{}')",
                esc(flag),
                esc(value)
            ))
            .await;
            None
        }
        "acct_flag_clear" => {
            db.raw(&format!(
                "DELETE FROM {flags} WHERE p_accid = {account} AND p_flag = '{}'",
                esc(name)
            ))
            .await;
            None
        }
        // time(nullptr) - GetAccountCreation()
        "acct_age" => {
            let created = one(db
                .raw(&format!(
                    "SELECT time_creation FROM {} WHERE id = {account}",
                    db.t("account")
                ))
                .await)
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
            Some((crate::unix_now() - created).to_string())
        }
        "acct_auto_login_get" => Some(
            one(db
                .raw(&format!(
                    "SELECT auto_login_charname FROM {} WHERE id = {account}",
                    db.t("account")
                ))
                .await)
            .unwrap_or_default(),
        ),
        // SetAutoLoginCharacterNameByAccountID: false for an account that does not exist
        "acct_auto_login_set" => {
            let found = !db
                .raw(&format!(
                    "SELECT id FROM {} WHERE id = {account}",
                    db.t("account")
                ))
                .await
                .is_empty();
            if found {
                db.raw(&format!(
                    "UPDATE {} SET auto_login_charname = '{}' WHERE id = {account}",
                    db.t("account"),
                    esc(name)
                ))
                .await;
            }
            Some(u8::from(found).to_string())
        }
        _ => None,
    }
}

/// The PEQ zone flag calls of a script for character `id` (`name`: the zone id): the database is the
/// state, as the C++ keeps it in step with its per-client set.
async fn peq_flag_lookup(db: &Db, what: &str, character: u32, name: &str) -> Option<String> {
    let table = db.t("character_peqzone_flags");
    let zone: u32 = name.parse().unwrap_or(0);
    let has = async {
        !db.raw(&format!(
            "SELECT 1 FROM {table} WHERE id = {character} AND zone_id = {zone} LIMIT 1"
        ))
        .await
        .is_empty()
    };
    match what {
        "peq_flag_has" => Some(u8::from(has.await).to_string()),
        "peq_flags" => Some(
            db.raw(&format!(
                "SELECT DISTINCT zone_id FROM {table} WHERE id = {character} ORDER BY zone_id"
            ))
            .await
            .iter()
            .filter_map(|r| cell(r, 0))
            .collect::<Vec<_>>()
            .join(","),
        ),
        "peq_flag_set" => {
            if !has.await {
                db.raw(&format!(
                    "INSERT INTO {table} (id, zone_id) VALUES ({character}, {zone})"
                ))
                .await;
            }
            None
        }
        "peq_flag_clear" => {
            db.raw(&format!(
                "DELETE FROM {table} WHERE id = {character} AND zone_id = {zone}"
            ))
            .await;
            None
        }
        _ => None,
    }
}

/// The recipe calls of a script (`QuestManager::GetRecipeName` / `HasRecipeLearned` / `GetRecipeMadeCount` /
/// `EnableRecipe` / `DisableRecipe`, `ZoneDatabase::GetRecipeComponentItemIDs` / `GetRecipeComponentCount`).
/// `name` carries the second argument: the item id, or the character id.
async fn recipe_lookup(db: &Db, what: &str, recipe: u32, name: &str) -> Option<String> {
    let col = |kind: &str| match kind {
        "success" => Some("successcount"),
        "fail" => Some("failcount"),
        "component" => Some("componentcount"),
        "salvage" => Some("salvagecount"),
        "container" => Some("iscontainer"),
        _ => None,
    };
    let exists = async {
        !db.raw(&format!(
            "SELECT id FROM {} WHERE id = {recipe}",
            db.t("tradeskill_recipe")
        ))
        .await
        .is_empty()
    };
    let num = |v: &str| v.parse::<i64>().unwrap_or(0);
    match what {
        "recipe_name" => Some(
            db.raw(&format!(
                "SELECT name FROM {} WHERE id = {recipe}",
                db.t("tradeskill_recipe")
            ))
            .await
            .first()
            .and_then(|r| cell(r, 0))
            .unwrap_or_default(),
        ),
        "recipe_learned" | "recipe_made" => {
            let rows = db
                .raw(&format!(
                    "SELECT madecount FROM {} WHERE char_id = {} AND recipe_id = {recipe}",
                    db.t("char_recipe_list"),
                    num(name)
                ))
                .await;
            let made = rows.first().and_then(|r| cell(r, 0));
            Some(if what == "recipe_learned" {
                u8::from(made.is_some()).to_string()
            } else {
                made.unwrap_or_else(|| "0".into())
            })
        }
        // EnableRecipe / DisableRecipe change the row and answer false: the C++ returns false after a
        // successful query (an `if (!Success())` guards its `return RowsAffected() > 0`)
        "recipe_enable" | "recipe_disable" => {
            if recipe > 0 {
                db.raw(&format!(
                    "UPDATE {} SET enabled = {} WHERE id = {recipe}",
                    db.t("tradeskill_recipe"),
                    u8::from(what == "recipe_enable")
                ))
                .await;
            }
            Some("0".into())
        }
        w => {
            if let Some(c) = w.strip_prefix("recipe_items_").and_then(col) {
                if !exists.await {
                    return Some(String::new());
                }
                return Some(
                    db.raw(&format!(
                        "SELECT item_id FROM {} WHERE recipe_id = {recipe} AND {c} >= 1 ORDER BY id ASC",
                        db.t("tradeskill_recipe_entries")
                    ))
                    .await
                    .iter()
                    .filter_map(|r| cell(r, 0))
                    .collect::<Vec<_>>()
                    .join(","),
                );
            }
            let c = w.strip_prefix("recipe_count_").and_then(col)?;
            if !exists.await {
                return Some("-1".into());
            }
            let v = db
                .raw(&format!(
                    "SELECT {c} FROM {} WHERE recipe_id = {recipe} AND item_id = {} ORDER BY id ASC LIMIT 1",
                    db.t("tradeskill_recipe_entries"),
                    num(name)
                ))
                .await
                .first()
                .and_then(|r| cell(r, 0));
            // the C++ answers an int8
            Some(v.map_or(-1, |v| i64::from(num(&v) as i8)).to_string())
        }
    }
}

/// Answers one call of the scripts.
/// `lua_send_parcel`: the parcel row for a character named or numbered, in the next free slot of the mailbox. The
/// answer is "slot", a tab and "name" (what world is told), nothing when the call is refused.
#[allow(clippy::too_many_arguments)]
async fn parcel_insert(
    db: &Db,
    name: &str,
    character_id: u32,
    item_id: u32,
    quantity: i32,
    augments: [u32; 6],
    from_name: String,
    note: String,
    max_items: i32,
) -> Option<String> {
    use eq_db_repos::tables::character_parcels::CharacterParcels;
    let table = db.t("character_data");
    let (id, name) = if character_id != 0 {
        let rows = db
            .raw(&format!(
                "SELECT name FROM {table} WHERE id = {character_id} LIMIT 1"
            ))
            .await;
        (character_id, rows.first().and_then(|r| cell(r, 0))?)
    } else {
        let rows = db
            .raw(&format!(
                "SELECT id, name FROM {table} WHERE name = '{}' LIMIT 1",
                esc(name)
            ))
            .await;
        let r = rows.first()?;
        (cell(r, 0)?.parse().ok()?, cell(r, 1)?)
    };
    if id == 0 || name.is_empty() {
        return None;
    }
    let mut conn = db.conn().await;
    let c = conn.as_mut().ok()?;
    let slot = db
        .repo::<CharacterParcels>()
        .get_next_free_parcel_slot(c, id, max_items.max(0) as u32)
        .await
        .ok()?;
    if slot < 0 {
        return None;
    }
    let row = CharacterParcels {
        char_id: id,
        item_id,
        aug_slot_1: augments[0],
        aug_slot_2: augments[1],
        aug_slot_3: augments[2],
        aug_slot_4: augments[3],
        aug_slot_5: augments[4],
        aug_slot_6: augments[5],
        slot_id: slot as u32,
        quantity: quantity as u32,
        from_name,
        note,
        sent_date: crate::trader::unix_now(),
        ..Default::default()
    };
    let out = db
        .repo::<CharacterParcels>()
        .insert_one(c, row)
        .await
        .ok()?;
    (out.id != 0).then(|| format!("{slot}	{name}"))
}

/// `Saylink::Silent` / `Saylink::Create` (`GetOrSaveSaylink`): the link text of `phrase` shown as `link_name`.
pub(crate) async fn saylink_text(db: &Db, phrase: &str, silent: bool, link_name: &str) -> String {
    // GetOrSaveSaylink: the phrase's row, inserted when there is none (id 0 when that fails)
    let find = || async {
        db.raw(&format!(
            "SELECT id FROM {} WHERE phrase = '{}' LIMIT 1",
            db.t("saylink"),
            esc(phrase)
        ))
        .await
        .first()
        .and_then(|r| cell(r, 0))
        .and_then(|v| v.parse::<u32>().ok())
    };
    // g_cached_saylinks: a phrase's row is looked up once (rows are only ever added)
    let key = (db.t("saylink"), phrase.to_string());
    let cached = saylink_cache()
        .lock()
        .ok()
        .and_then(|c| c.get(&key).copied());
    let id = match cached {
        Some(id) => id,
        None => match find().await {
            Some(id) => id,
            None => {
                db.raw(&format!(
                    "INSERT INTO {} (phrase) VALUES ('{}')",
                    db.t("saylink"),
                    esc(phrase)
                ))
                .await;
                find().await.unwrap_or(0)
            }
        },
    };
    if id > 0
        && let Ok(mut c) = saylink_cache().lock()
    {
        c.insert(key, id);
    }
    crate::inventory::quest_saylink(id, silent, link_name)
}

pub async fn run(db: &Db, call: DataCall) -> Option<String> {
    match call {
        DataCall::ParcelInsert {
            name,
            character_id,
            item_id,
            quantity,
            augments,
            from_name,
            note,
            max_items,
        } => {
            parcel_insert(
                db,
                &name,
                character_id,
                item_id,
                quantity,
                augments,
                from_name,
                note,
                max_items,
            )
            .await
        }
        DataCall::BucketGet { scope, key } => Some(bucket_get(db, &scope, &key).await),
        DataCall::BucketExpires { scope, key } => {
            Some(bucket_expiry(db, &scope, &key, false).await)
        }
        DataCall::BucketRemaining { scope, key } => {
            Some(bucket_expiry(db, &scope, &key, true).await)
        }
        DataCall::BucketSet {
            scope,
            key,
            value,
            expires,
        } => {
            bucket_set(db, &scope, &key, &value, &expires).await;
            None
        }
        DataCall::BucketDelete { scope, key } => Some(
            if bucket_delete(db, &scope, &key).await {
                "1"
            } else {
                "0"
            }
            .to_string(),
        ),
        DataCall::GlobalGet {
            name,
            npc_id,
            char_id,
            zone_id,
        } => {
            let rows = db
                .raw(&format!(
                    "SELECT `value` FROM {} WHERE name = '{}' AND (npcid = 0 OR npcid = {npc_id}) \
                     AND (charid = 0 OR charid = {char_id}) AND (zoneid = 0 OR zoneid = {zone_id}) \
                     AND (expdate IS NULL OR expdate > {sql_unix}) LIMIT 1",
                    db.t("quest_globals"),
                    esc(&name),
                    sql_unix = eq_clock::sql_unix_time()
                ))
                .await;
            rows.first().and_then(|r| cell(r, 0))
        }
        DataCall::GlobalSet {
            name,
            value,
            npc_id,
            char_id,
            zone_id,
            duration,
        } => {
            // Mob::InsertQuestGlobal: REPLACE INTO quest_globals, expdate now + duration or NULL
            let exp = match qg_duration(&duration) {
                None => "NULL".to_string(),
                Some(d) => format!("{sql_unix} + {d}", sql_unix = eq_clock::sql_unix_time()),
            };
            db.raw(&format!(
                "REPLACE INTO {} (charid, npcid, zoneid, name, value, expdate) VALUES ({char_id}, {npc_id}, {zone_id}, '{}', '{}', {exp})",
                db.t("quest_globals"),
                esc(&name),
                esc(&value)
            ))
            .await;
            None
        }
        DataCall::GlobalsAll {
            npc_id,
            char_id,
            zone_id,
        } => {
            // QGlobalCache::GetQGlobals: the npc's cache (npcid = npc), the character's (charid =
            // char, npcid 0) and the zone's (npcid 0, charid 0, this zone or all), each filtered
            // to what matches the three ids (0 = all) and is unexpired; later ones win a name
            let rows = db
                .raw(&format!(
                    "SELECT name, `value` FROM {} WHERE (npcid = 0 OR npcid = {npc_id}) \
                     AND (charid = 0 OR charid = {char_id}) AND (zoneid = 0 OR zoneid = {zone_id}) \
                     AND (expdate IS NULL OR expdate > {sql_unix}) \
                     ORDER BY CASE WHEN npcid <> 0 THEN 0 WHEN charid <> 0 THEN 1 ELSE 2 END",
                    db.t("quest_globals"),
                    sql_unix = eq_clock::sql_unix_time()
                ))
                .await;
            Some(globals_reply(rows.iter().filter_map(|r| {
                Some((cell(r, 0)?, cell(r, 1).unwrap_or_default()))
            })))
        }
        DataCall::SpawnConditionGet {
            zone,
            instance,
            condition,
        } => {
            // the saved value of the zone's condition, else the condition's own default
            let z = esc(&zone);
            let v = db
                .raw(&format!(
                    "SELECT `value` FROM {} WHERE `zone` = '{z}' AND instance_id = {instance} AND id = {condition}",
                    db.t("spawn_condition_values")
                ))
                .await;
            let v = match v.first().and_then(|r| r.first()).cloned().flatten() {
                Some(b) => Some(b),
                None => db
                    .raw(&format!(
                        "SELECT `value` FROM {} WHERE `zone` = '{z}' AND id = {condition}",
                        db.t("spawn_conditions")
                    ))
                    .await
                    .first()
                    .and_then(|r| r.first())
                    .cloned()
                    .flatten(),
            };
            Some(String::from_utf8_lossy(&v.unwrap_or_else(|| b"0".to_vec())).into_owned())
        }
        DataCall::InstanceCharacters { instance } => {
            let ids = db.get_characters_in_instance(instance as u16).await;
            Some(ids.iter().map(u32::to_string).collect::<Vec<_>>().join(","))
        }
        DataCall::NameFilter { name } => Some(
            if crate::titles::check_name_filter(db, &name, false).await {
                "1"
            } else {
                "0"
            }
            .to_string(),
        ),
        // TaskManager::GetCurrentDzTaskID: only shared tasks have a dynamic zone
        DataCall::DzTaskId { dz_id } => Some(
            db.raw(&format!(
                "SELECT task_id FROM {} WHERE id = (SELECT shared_task_id FROM {} WHERE dynamic_zone_id = {dz_id})",
                db.t("shared_tasks"),
                db.t("shared_task_dynamic_zones")
            ))
            .await
            .first()
            .and_then(|r| cell(r, 0))
            .unwrap_or_else(|| "0".into()),
        ),
        DataCall::TitleCheck { char_id, title_set } => {
            let n = db
                .raw(&format!(
                    "SELECT COUNT(*) FROM {} WHERE char_id = {char_id} AND title_set = {title_set}",
                    db.t("player_titlesets")
                ))
                .await
                .first()
                .and_then(|r| cell(r, 0))
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            Some(if n > 0 { "1" } else { "0" }.to_string())
        }
        DataCall::TitleEnable { char_id, title_set } => {
            // Client::EnableTitle: not twice
            let have = Box::pin(run(db, DataCall::TitleCheck { char_id, title_set })).await;
            if have.as_deref() != Some("1") {
                db.raw(&format!(
                    "INSERT INTO {} (char_id, title_set) VALUES ({char_id}, {title_set})",
                    db.t("player_titlesets")
                ))
                .await;
            }
            None
        }
        DataCall::KeyRingCheck { char_id, item_id } => {
            let n = db
                .raw(&format!(
                    "SELECT COUNT(*) FROM {} WHERE char_id = {char_id} AND item_id = {item_id}",
                    db.t("keyring")
                ))
                .await
                .first()
                .and_then(|r| cell(r, 0))
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            Some(if n > 0 { "1" } else { "0" }.to_string())
        }
        DataCall::KeyRingList { char_id } => Some(
            db.raw(&format!(
                "SELECT item_id FROM {} WHERE char_id = {char_id} ORDER BY item_id ASC",
                db.t("keyring")
            ))
            .await
            .iter()
            .filter_map(|r| cell(r, 0))
            .collect::<Vec<_>>()
            .join(","),
        ),
        DataCall::DzLockouts { char_id } => {
            let now = crate::unix_now();
            Some(
                db.dz_character_lockouts(char_id)
                    .await
                    .iter()
                    .filter(|l| !l.is_expired(now))
                    .map(|l| {
                        format!(
                            "{}	{}	{}	{}",
                            l.expedition,
                            l.event,
                            (l.expire_time - now).max(0),
                            l.uuid
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(
                        "
",
                    ),
            )
        }
        DataCall::KeyRingClear { char_id } => {
            db.raw(&format!(
                "DELETE FROM {} WHERE char_id = {char_id}",
                db.t("keyring")
            ))
            .await;
            Some("1".into())
        }
        DataCall::KeyRingRemove { char_id, item_id } => {
            db.raw(&format!(
                "DELETE FROM {} WHERE char_id = {char_id} AND item_id = {item_id}",
                db.t("keyring")
            ))
            .await;
            Some("1".into())
        }
        DataCall::Saylink {
            phrase,
            silent,
            link_name,
        } => {
            Some(saylink_text(db, &phrase, silent, &link_name).await)
        }
        DataCall::NameLookup { what, id, name } => {
            if what.starts_with("recipe_") {
                return recipe_lookup(db, what, id, &name).await;
            }
            // Client account flags, the account's age and its auto login character (`account_flags`, `account`)
            if what.starts_with("acct_") {
                return account_lookup(db, what, id, &name).await;
            }
            // ZoneStore::GetZoneIDByLongName / GetZoneShortNameByLongName: the first row with that long name
            if let Some(col) = what.strip_prefix("zone_by_long_name_") {
                let col = if col == "id" {
                    "zoneidnumber"
                } else {
                    "short_name"
                };
                return Some(
                    db.raw(&format!(
                        "SELECT {col} FROM {} WHERE long_name = '{}' ORDER BY id LIMIT 1",
                        db.t("zone"),
                        esc(&name)
                    ))
                    .await
                    .first()
                    .and_then(|r| cell(r, 0))
                    .unwrap_or_default(),
                );
            }
            // ZoneDatabase::CountCharacterCorpsesByZoneID
            if what == "corpse_count_zone" {
                return db
                    .raw(&format!(
                        "SELECT COUNT(*) FROM {} WHERE `charid` = {id} AND `zone_id` = {}",
                        db.t("character_corpses"),
                        name.parse::<u32>().unwrap_or(0)
                    ))
                    .await
                    .first()
                    .and_then(|r| cell(r, 0));
            }
            // Zone::GetCurrencyID / GetCurrencyItemID (the first alternate_currency row that matches)
            if what == "currency_id" || what == "currency_item_id" {
                if id == 0 {
                    return Some("0".into());
                }
                let (col, key) = if what == "currency_id" {
                    ("id", "item_id")
                } else {
                    ("item_id", "id")
                };
                return Some(
                    db.raw(&format!(
                        "SELECT {col} FROM {} WHERE {key} = {id} ORDER BY id LIMIT 1",
                        db.t("alternate_currency")
                    ))
                    .await
                    .first()
                    .and_then(|r| cell(r, 0))
                    .unwrap_or_else(|| "0".into()),
                );
            }
            // the zone's graveyard row (`Zone::Init` reads it): "zone_id,x,y,z,heading", "0,0,0,0,0" without one
            if what == "graveyard" {
                let row = if id == 0 {
                    vec![]
                } else {
                    db.raw(&format!(
                        "SELECT zone_id, x, y, z, heading FROM {} WHERE id = {id}",
                        db.t("graveyard")
                    ))
                    .await
                };
                return Some(match row.first() {
                    Some(r) => (0..5)
                        .map(|i| cell(r, i).unwrap_or_else(|| "0".into()))
                        .collect::<Vec<_>>()
                        .join(","),
                    None => "0,0,0,0,0".into(),
                });
            }
            // QuestManager::GetInstanceIDs(zone name, character): the character's instances in that zone
            if what == "instance_ids" {
                let zone_id: u32 = db
                    .raw(&format!(
                        "SELECT zoneidnumber FROM {} WHERE short_name = '{}' ORDER BY id LIMIT 1",
                        db.t("zone"),
                        esc(&name)
                    ))
                    .await
                    .first()
                    .and_then(|r| cell(r, 0))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                return Some(
                    db.get_instance_ids(zone_id, id)
                        .await
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
            // ZoneDatabase::GetCharacterCorpseCount / GetCharacterCorpseID(character, nth corpse)
            if what == "corpse_item_at" {
                // ZoneDatabase::GetCharacterCorpseItemAt: Corpse::GetWornItem of the loaded corpse
                let sql = format!(
                    "SELECT i.item_id FROM {} i JOIN {} c ON c.id = i.corpse_id \
                     WHERE i.corpse_id = {id} AND i.equip_slot = {} LIMIT 1",
                    db.t("character_corpse_items"),
                    db.t("character_corpses"),
                    name.parse::<u16>().unwrap_or(0)
                );
                return Some(
                    db.raw(&sql)
                        .await
                        .first()
                        .and_then(|r| cell(r, 0))
                        .unwrap_or_else(|| "0".into()),
                );
            }
            if what == "corpse_count" || what == "corpse_nth" {
                let t = db.t("character_corpses");
                let sql = if what == "corpse_count" {
                    format!("SELECT COUNT(*) FROM {t} WHERE `charid` = {id}")
                } else {
                    format!(
                        "SELECT id FROM {t} WHERE `charid` = {id} LIMIT {}, 1",
                        name.parse::<u8>().unwrap_or(0)
                    )
                };
                return Some(
                    db.raw(&sql)
                        .await
                        .first()
                        .and_then(|r| cell(r, 0))
                        .unwrap_or_else(|| "0".into()),
                );
            }
            // Client::HasPEQZoneFlag / GetPEQZoneFlags / SetPEQZoneFlag / ClearPEQZoneFlag (`character_peqzone_flags`)
            if what.starts_with("peq_flag") {
                return peq_flag_lookup(db, what, id, &name).await;
            }
            // ZoneDatabase::Get(AA)EXPModifierByCharID: "aa,exp" of the character for "zone,version"
            if what == "exp_modifier" {
                let (zone, version) = name.split_once(',')?;
                let (aa, exp) = crate::exp_modifiers::read_row(
                    db,
                    id,
                    zone.parse().ok()?,
                    version.parse().ok()?,
                )
                .await;
                return Some(format!("{aa},{exp}"));
            }
            // the names of the constant tables need no database
            match what {
                "skill_name" => {
                    return Some(
                        crate::gm_names::SKILL_NAMES
                            .iter()
                            .find(|(i, _)| u32::from(*i) == id)
                            .map_or("", |(_, n)| n)
                            .to_string(),
                    );
                }
                "language_name" => {
                    return Some(
                        crate::gm_names::LANGUAGE_NAMES
                            .get(id as usize)
                            .copied()
                            .unwrap_or("")
                            .to_string(),
                    );
                }
                "body_type_name" => {
                    return Some(
                        crate::gm_names::BODY_TYPE_NAMES
                            .iter()
                            .find(|(i, _)| *i == id)
                            .map_or("UNKNOWN BODY TYPE", |(_, n)| n)
                            .to_string(),
                    );
                }
                // Strings::SecondsToTime(int) / Strings::TimeToSeconds(string): the seconds go through as a u32
                "seconds_to_time" => {
                    return Some(crate::strings::seconds_to_time(i64::from(id as i32)));
                }
                "time_to_seconds" => return Some((time_to_seconds(&name) as u32).to_string()),
                // get_hex_color_code (strcasecmp) and popup_color_message (a std::map find: exact case)
                "hex_color" | "hex_color_exact" => {
                    let exact = what == "hex_color_exact";
                    return Some(
                        crate::dialogue_tables::HTML_COLORS
                            .iter()
                            .find(|(n, _)| if exact { *n == name } else { n.eq_ignore_ascii_case(&name) })
                            .map_or("", |(_, c)| c)
                            .to_string(),
                    );
                }
                // LDoNTheme::GetName
                "ldon_theme_name" => {
                    return Some(
                        [
                            "Unused",
                            "Deepest Guk",
                            "Miragul's Menagerie",
                            "Mistmoore Catacombs",
                            "Rujarkian Hills",
                            "Takish-Hiz",
                        ]
                        .get(id as usize)
                        .copied()
                        .unwrap_or("UNKNOWN LDON THEME")
                        .to_string(),
                    );
                }
                _ => {}
            }
            // (table, column answered, where) of each lookup; the character, guild and group tables are the
            // main database's, the npc types the content database's (`db.t`)
            let (table, col, filter) = match what {
                // Database::GetCharName
                "char_name" => ("character_data", "name", format!("id = {id}")),
                "char_id" => ("character_data", "id", format!("name = '{}'", esc(&name))),
                // Database::GetGuildIDByCharID
                "guild_id" => ("guild_members", "guild_id", format!("char_id = {id}")),
                "guild_name" => ("guilds", "name", format!("id = {id}")),
                "group_id" => ("group_id", "group_id", format!("character_id = {id}")),
                "raid_id" => ("raid_members", "raidid", format!("charid = {id}")),
                "npc_name" | "clean_npc_name" => ("npc_types", "name", format!("id = {id}")),
                "faction_name" => ("faction_list", "name", format!("id = {id}")),
                _ => return None,
            };
            if id == 0 && name.is_empty() {
                return None;
            }
            // QuestManager::getguildnamebyid(int guild_id): `if (guild_id > 0)`; the Lua number -1 arrives as 4294967295
            if what == "guild_name" && id as i32 <= 0 {
                return None;
            }
            let rows = db
                .raw(&format!(
                    "SELECT `{col}` FROM {} WHERE {filter}",
                    db.t(table)
                ))
                .await;
            // GetGroupIDByCharID / GetRaidIDByCharID answer only when there is exactly one row
            if matches!(what, "group_id" | "raid_id") && rows.len() != 1 {
                return None;
            }
            let first = rows.first().and_then(|r| cell(r, 0));
            // GuildManager::GetGuildName of a guild that does not exist (QuestManager::getguildnamebyid, questmgr.cpp:3714)
            if what == "guild_name" && first.is_none() {
                return Some("Invalid Guild".to_string());
            }
            let v = first?;
            Some(if what == "clean_npc_name" {
                String::from_utf8_lossy(&crate::chat::clean_mob_name(v.as_bytes())).into_owned()
            } else {
                v
            })
        }
        DataCall::ItemName { item_id } => db
            .raw(&format!(
                "SELECT Name FROM {} WHERE id = {item_id}",
                db.t("items")
            ))
            .await
            .first()
            .and_then(|r| cell(r, 0)),
        DataCall::CorpseCount { char_id, buried } => {
            // ZoneDatabase::CountCharacterCorpses / GetCharacterBuriedCorpseCount
            let only = if buried { " AND `is_buried` = 1" } else { "" };
            let n = db
                .raw(&format!(
                    "SELECT COUNT(*) FROM {} WHERE `charid` = {char_id}{only}",
                    db.t("character_corpses")
                ))
                .await
                .first()
                .and_then(|r| cell(r, 0))
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            Some(n.to_string())
        }
        DataCall::BuryFirstCorpse { char_id } => {
            // GetFirstCorpseID, then BuryCharacterCorpse (its result is not checked upstream)
            let id = db
                .raw(&format!(
                    "SELECT id FROM {} WHERE `charid` = {char_id} AND `is_buried` = 0 \
                     ORDER BY `time_of_death` LIMIT 1",
                    db.t("character_corpses")
                ))
                .await
                .first()
                .and_then(|r| cell(r, 0))
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            if id != 0 {
                db.raw(&format!(
                    "UPDATE {} SET `is_buried` = 1 WHERE `id` = {id}",
                    db.t("character_corpses")
                ))
                .await;
            }
            Some(id.to_string())
        }
        DataCall::IpExemption { ip } => db
            .raw(&format!(
                "SELECT `exemption_amount` FROM {} WHERE `exemption_ip` = '{}'",
                db.t("ip_exemptions"),
                eq_db_repos::escape(&ip)
            ))
            .await
            .first()
            .and_then(|r| cell(r, 0)),
        DataCall::SetIpExemption { ip, amount } => {
            // Database::SetIPExemption: the row's amount, a new row when the address has none
            let esc = eq_db_repos::escape(&ip);
            let t = db.t("ip_exemptions");
            let found = !db
                .raw(&format!(
                    "SELECT `exemption_id` FROM {t} WHERE `exemption_ip` = '{esc}'"
                ))
                .await
                .is_empty();
            let q = if found {
                format!(
                    "UPDATE {t} SET `exemption_amount` = {amount} WHERE `exemption_ip` = '{esc}'"
                )
            } else {
                format!(
                    "INSERT INTO {t} (`exemption_ip`, `exemption_amount`) VALUES ('{esc}', {amount})"
                )
            };
            db.raw(&q).await;
            None
        }
        DataCall::ItemOnCorpse { char_id, item_id } => {
            // Client::HasItemOnCorpse: any of the character's corpses, the item or one of its augments
            let corpses = db
                .raw(&format!(
                    "SELECT id FROM {} WHERE charid = {char_id}",
                    db.t("character_corpses")
                ))
                .await;
            let ids: Vec<String> = corpses.iter().filter_map(|r| cell(r, 0)).collect();
            if ids.is_empty() {
                return Some("0".to_string());
            }
            let n = db
                .raw(&format!(
                    "SELECT COUNT(*) FROM {} WHERE corpse_id IN ({}) AND (item_id = {item_id} \
                     OR aug_1 = {item_id} OR aug_2 = {item_id} OR aug_3 = {item_id} \
                     OR aug_4 = {item_id} OR aug_5 = {item_id} OR aug_6 = {item_id})",
                    db.t("character_corpse_items"),
                    ids.join(", ")
                ))
                .await
                .first()
                .and_then(|r| cell(r, 0))
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            Some(if n > 0 { "1" } else { "0" }.to_string())
        }
        DataCall::MembersHaveDzLockout {
            raid,
            id,
            expedition,
            event,
        } => {
            // the members in the zone and out of it alike: their saved lockouts
            let (table, member, by) = if raid {
                ("raid_members", "m.charid", "m.raidid = {id} AND m.bot_id = 0")
            } else {
                ("group_id", "m.character_id", "m.group_id = {id}")
            };
            let n = db
                .raw(&format!(
                    "SELECT COUNT(*) FROM {l} l JOIN {m} m ON {member} = l.character_id WHERE {by} \
                     AND l.expire_time > {sql_now} AND l.expedition_name = '{e}' AND l.event_name = '{ev}'",
                    l = db.t("character_expedition_lockouts"),
                    m = db.t(table),
                    by = by.replace("{id}", &id.to_string()),
                    e = esc(&expedition),
                    ev = esc(&event),
                    sql_now = eq_clock::sql_now()
                ))
                .await
                .first()
                .and_then(|r| cell(r, 0))
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            Some(if n > 0 { "1" } else { "0" }.to_string())
        }
        DataCall::HasDzLockout {
            char_id,
            expedition,
            event,
        } => Some(
            if db
                .dz_character_lockouts(char_id)
                .await
                .iter()
                .any(|l| l.expedition == expedition && l.event == event)
            {
                "1"
            } else {
                "0"
            }
            .to_string(),
        ),
        DataCall::AltCurrencyValue {
            char_id,
            currency_id,
        } => Some(
            db.raw(&format!(
                "SELECT amount FROM {} WHERE char_id = {char_id} AND currency_id = {currency_id}",
                db.t("character_alt_currency")
            ))
            .await
            .first()
            .and_then(|r| cell(r, 0))
            .unwrap_or_else(|| "0".into()),
        ),
        DataCall::LearnRecipe { char_id, recipe_id } => {
            // Client::LearnRecipe: a known recipe or one that does not exist does nothing
            let known = !db
                .raw(&format!(
                    "SELECT 1 FROM {} WHERE char_id = {char_id} AND recipe_id = {recipe_id} LIMIT 1",
                    db.t("char_recipe_list")
                ))
                .await
                .is_empty();
            let name = db
                .raw(&format!(
                    "SELECT name FROM {} WHERE id = {recipe_id}",
                    db.t("tradeskill_recipe")
                ))
                .await
                .first()
                .and_then(|r| cell(r, 0));
            if known || name.is_none() {
                return None;
            }
            db.raw(&format!(
                "REPLACE INTO {} (recipe_id, char_id, madecount) VALUES ({recipe_id}, {char_id}, 0)",
                db.t("char_recipe_list")
            ))
            .await;
            name
        }
        DataCall::KeyRingAdd { char_id, item_id } => {
            // Client::KeyRingAdd: not twice, not item 0
            let have = Box::pin(run(db, DataCall::KeyRingCheck { char_id, item_id })).await;
            if item_id == 0 || have.as_deref() == Some("1") {
                return Some("0".to_string());
            }
            db.raw(&format!(
                "INSERT INTO {} (char_id, item_id) VALUES ({char_id}, {item_id})",
                db.t("keyring")
            ))
            .await;
            Some("1".to_string())
        }
        DataCall::GuildPublicNote { char_id } => {
            crate::guilds::GuildManager::get_char_info(db, char_id)
                .await
                .map(|g| g.public_note)
        }
        DataCall::GlobalDelete {
            name,
            npc_id,
            char_id,
            zone_id,
        } => {
            db.raw(&format!(
                "DELETE FROM {} WHERE name = '{}' AND (npcid = 0 OR npcid = {npc_id}) \
                 AND (charid = 0 OR charid = {char_id}) AND (zoneid = {zone_id} OR zoneid = 0)",
                db.t("quest_globals"),
                esc(&name)
            ))
            .await;
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_forms() {
        assert_eq!(expires_unix("", 1000), 0);
        assert_eq!(expires_unix("90", 1000), 1090);
        assert_eq!(expires_unix("5m", 1000), 1300);
        assert_eq!(expires_unix("h2", 1000), 1000 + 7200);
        assert_eq!(expires_unix("1d", 0), 86400);
        assert_eq!(time_to_seconds("f"), 0);
    }

    #[test]
    fn globals_reply_pairs() {
        let r = globals_reply(
            [("a".to_string(), "1".to_string()), ("b".into(), "".into())].into_iter(),
        );
        assert_eq!(r, "a\x001\x00b\x00");
        assert_eq!(globals_reply(std::iter::empty()), "");
    }

    #[test]
    fn quest_global_durations() {
        assert_eq!(qg_duration("F"), None);
        assert_eq!(qg_duration("M5"), Some(300));
        assert_eq!(qg_duration("H1"), Some(3600));
        assert_eq!(qg_duration("D2"), Some(172_800));
        assert_eq!(qg_duration("S7"), Some(7));
        assert_eq!(qg_duration(""), Some(0));
        assert_eq!(qg_duration("X9"), Some(0));
    }

    #[test]
    fn nested_keys_are_json_under_the_top_key() {
        let a = nested_set("{}", &["a", "b"], "1").unwrap();
        assert_eq!(a, r#"{"a":{"b":"1"}}"#);
        let b = nested_set(&a, &["a", "c"], "2").unwrap();
        assert_eq!(nested_get(&b, &["a", "c"]).as_deref(), Some("2"));
        assert_eq!(
            nested_get(&b, &["a"]).as_deref(),
            Some(r#"{"b":"1","c":"2"}"#)
        );
        // an object is not overwritten by a value
        assert!(nested_set(&b, &["a"], "x").is_none());
        let d = nested_delete(&b, &["a", "b"]).unwrap();
        assert_eq!(nested_get(&d, &["a", "b"]), None);
        assert!(nested_delete(&d, &["a", "zz"]).is_none());
        // a plain value as the parent is replaced by an object
        assert_eq!(nested_set("hello", &["k"], "v").unwrap(), r#"{"k":"v"}"#);
    }

    #[test]
    fn scope_filters() {
        let s = BucketScope {
            character_id: 5,
            ..Default::default()
        };
        assert_eq!(
            filters(&s),
            "character_id = 5 AND account_id = 0 AND npc_id = 0 AND bot_id = 0 AND zone_id = 0 AND instance_id = 0"
        );
        let z = BucketScope {
            zone_id: 2,
            instance_id: 7,
            ..Default::default()
        };
        assert!(filters(&z).ends_with("zone_id = 2 AND instance_id = 7"));
    }
}

#[cfg(test)]
mod name_table_tests {
    use super::*;

    #[tokio::test]
    async fn constant_name_lookups_need_no_database() {
        let db = crate::itest::dead_db();
        let get = |what: &'static str, id: u32, name: &str| {
            let name = name.to_string();
            let db = db.clone();
            async move { run(&db, DataCall::NameLookup { what, id, name }).await }
        };
        assert_eq!(get("skill_name", 0, "").await.as_deref(), Some("1H Blunt"));
        assert_eq!(
            get("skill_name", 77, "").await.as_deref(),
            Some("2H Piercing")
        );
        assert_eq!(get("skill_name", 78, "").await.as_deref(), Some(""));
        assert_eq!(
            get("language_name", 0, "").await.as_deref(),
            Some("Common Tongue")
        );
        assert_eq!(get("language_name", 200, "").await.as_deref(), Some(""));
        assert_eq!(
            get("body_type_name", 3, "").await.as_deref(),
            Some("Undead")
        );
        assert_eq!(
            get("body_type_name", 9999, "").await.as_deref(),
            Some("UNKNOWN BODY TYPE")
        );
        assert_eq!(
            get("hex_color", 0, "BLACK").await.as_deref(),
            Some("#000000")
        );
        assert_eq!(get("hex_color", 0, "nope").await.as_deref(), Some(""));
        // popup_color_message looks the name up with a std::map find: exact case
        assert_eq!(
            get("hex_color_exact", 0, "black").await.as_deref(),
            Some("#000000")
        );
        assert_eq!(
            get("hex_color_exact", 0, "BLACK").await.as_deref(),
            Some("")
        );
        assert_eq!(
            get("seconds_to_time", 3723, "").await.as_deref(),
            Some("1 Hour, 2 Minutes, and 3 Seconds")
        );
        assert_eq!(
            get("seconds_to_time", (-5i32) as u32, "").await.as_deref(),
            Some("Unknown")
        );
        assert_eq!(
            get("time_to_seconds", 0, "2h").await.as_deref(),
            Some("7200")
        );
        assert_eq!(get("time_to_seconds", 0, "").await.as_deref(), Some("0"));
        assert_eq!(
            get("ldon_theme_name", 3, "").await.as_deref(),
            Some("Mistmoore Catacombs")
        );
        assert_eq!(
            get("ldon_theme_name", 9, "").await.as_deref(),
            Some("UNKNOWN LDON THEME")
        );
    }
}

#[cfg(test)]
mod db_tests {
    use super::*;

    #[tokio::test]
    async fn buckets_and_globals_round_trip_on_scratch_tables() {
        crate::itest::with_scratch(
            &[("data_buckets", ""), ("quest_globals", "")],
            |db| async move {
                let pc = BucketScope {
                    character_id: 55,
                    ..Default::default()
                };
                let acct = BucketScope {
                    account_id: 9,
                    ..Default::default()
                };
                let get = |scope: BucketScope, key: &str| {
                    run(
                        &db,
                        DataCall::BucketGet {
                            scope,
                            key: key.into(),
                        },
                    )
                };
                let set = |scope: BucketScope, key: &str, value: &str, expires: &str| {
                    run(
                        &db,
                        DataCall::BucketSet {
                            scope,
                            key: key.into(),
                            value: value.into(),
                            expires: expires.into(),
                        },
                    )
                };
                set(pc.clone(), "k", "v1", "").await;
                assert_eq!(get(pc.clone(), "k").await.as_deref(), Some("v1"));
                // scopes are separate
                assert_eq!(get(acct.clone(), "k").await.as_deref(), Some(""));
                set(pc.clone(), "k", "v2", "").await;
                assert_eq!(get(pc.clone(), "k").await.as_deref(), Some("v2"));
                // nested keys live in the parent's JSON
                set(pc.clone(), "n.a", "1", "").await;
                set(pc.clone(), "n.b", "2", "").await;
                assert_eq!(get(pc.clone(), "n.b").await.as_deref(), Some("2"));
                assert_eq!(
                    get(pc.clone(), "n").await.as_deref(),
                    Some(r#"{"a":"1","b":"2"}"#)
                );
                // a bucket past its expiry reads as nothing and is deleted
                set(pc.clone(), "gone", "x", "1").await;
                db.raw(&format!(
                    "UPDATE {} SET expires = 5 WHERE `key` = 'gone'",
                    db.t("data_buckets")
                ))
                .await;
                assert_eq!(get(pc.clone(), "gone").await.as_deref(), Some(""));
                let left = db
                    .raw(&format!(
                        "SELECT id FROM {} WHERE `key` = 'gone'",
                        db.t("data_buckets")
                    ))
                    .await;
                assert!(left.is_empty());
                let del = run(
                    &db,
                    DataCall::BucketDelete {
                        scope: pc.clone(),
                        key: "k".into(),
                    },
                )
                .await;
                assert_eq!(del.as_deref(), Some("1"));
                // a second delete finds no row: DeleteWhere's rows affected, 0, is false
                let again = run(
                    &db,
                    DataCall::BucketDelete {
                        scope: pc.clone(),
                        key: "k".into(),
                    },
                )
                .await;
                assert_eq!(again.as_deref(), Some("0"));
                assert_eq!(get(pc, "k").await.as_deref(), Some(""));

                // quest globals: the char's own, the npc's, a global one
                let setg = |name: &str, value: &str, npc_id, char_id, zone_id, duration: &str| {
                    run(
                        &db,
                        DataCall::GlobalSet {
                            name: name.into(),
                            value: value.into(),
                            npc_id,
                            char_id,
                            zone_id,
                            duration: duration.into(),
                        },
                    )
                };
                let getg = |name: &str, npc_id, char_id, zone_id| {
                    run(
                        &db,
                        DataCall::GlobalGet {
                            name: name.into(),
                            npc_id,
                            char_id,
                            zone_id,
                        },
                    )
                };
                setg("q", "1", 0, 55, 2, "M5").await;
                setg("forever", "f", 0, 0, 0, "F").await;
                setg("old", "x", 0, 55, 2, "S0").await;
                assert_eq!(getg("q", 0, 55, 2).await.as_deref(), Some("1"));
                assert_eq!(getg("q", 0, 56, 2).await, None, "another character");
                assert_eq!(getg("q", 0, 55, 3).await, None, "another zone");
                assert_eq!(getg("forever", 9, 9, 9).await.as_deref(), Some("f"));
                run(
                    &db,
                    DataCall::GlobalDelete {
                        name: "q".into(),
                        npc_id: 0,
                        char_id: 55,
                        zone_id: 2,
                    },
                )
                .await;
                assert_eq!(getg("q", 0, 55, 2).await, None);
            },
        )
        .await;
    }

    /// eq.check_name_filter: the length, letters, repeats and the `name_filter` rows (a given name).
    /// TaskManager::GetCurrentDzTaskID: the task id of the shared task holding the dynamic zone, 0 for none.
    /// Before, eq.get_dz_task_id did not exist.
    #[tokio::test]
    async fn dz_task_id_reads_the_shared_task_of_the_dz() {
        let tables = [
            ("shared_tasks", "id = 0"),
            ("shared_task_dynamic_zones", "shared_task_id = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (id, task_id) VALUES (900001, 77)",
                db.t("shared_tasks")
            ))
            .await;
            db.raw(&format!(
                "INSERT INTO {} (shared_task_id, dynamic_zone_id) VALUES (900001, 900002)",
                db.t("shared_task_dynamic_zones")
            ))
            .await;
            let id = |dz_id| run(&db, DataCall::DzTaskId { dz_id });
            assert_eq!(id(900002).await.as_deref(), Some("77"));
            assert_eq!(id(900003).await.as_deref(), Some("0"));
        })
        .await;
    }

    #[tokio::test]
    async fn the_name_filter_of_a_script() {
        crate::itest::with_scratch(&[("name_filter", "id = 0")], |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (name) VALUES ('Ogre')",
                db.t("name_filter")
            ))
            .await;
            for (name, ok) in [
                ("Bobby", true),
                ("Bob", false),
                ("Bobbby", false),
                ("Bob1x", false),
                ("Averyverylongname", false),
                ("Bigogreman", false),
            ] {
                let r = run(&db, DataCall::NameFilter { name: name.into() }).await;
                assert_eq!(r.as_deref() == Some("1"), ok, "{name}");
            }
        })
        .await;
    }

    #[tokio::test]
    async fn title_sets_are_given_once_and_checked() {
        crate::itest::with_scratch(&[("player_titlesets", "")], |db| async move {
            let chk = || {
                run(
                    &db,
                    DataCall::TitleCheck {
                        char_id: 55,
                        title_set: 9,
                    },
                )
            };
            assert_eq!(chk().await.as_deref(), Some("0"));
            for _ in 0..2 {
                run(
                    &db,
                    DataCall::TitleEnable {
                        char_id: 55,
                        title_set: 9,
                    },
                )
                .await;
            }
            assert_eq!(chk().await.as_deref(), Some("1"));
            let n = db
                .raw(&format!(
                    "SELECT COUNT(*) FROM {}",
                    db.t("player_titlesets")
                ))
                .await;
            assert_eq!(cell(&n[0], 0).as_deref(), Some("1"));
        })
        .await;
    }

    #[tokio::test]
    async fn corpse_count_and_nth_corpse_of_a_character() {
        crate::itest::with_scratch(&[("character_corpses", "")], |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (id, charid, zone_id) VALUES (31, 9, 2), (32, 9, 3), (33, 8, 2)",
                db.t("character_corpses")
            ))
            .await;
            let get = |what: &'static str, id: u32, name: &str| {
                run(
                    &db,
                    DataCall::NameLookup {
                        what,
                        id,
                        name: name.to_string(),
                    },
                )
            };
            assert_eq!(get("corpse_count", 9, "").await.as_deref(), Some("2"));
            assert_eq!(get("corpse_count", 7, "").await.as_deref(), Some("0"));
            assert_eq!(get("corpse_nth", 9, "0").await.as_deref(), Some("31"));
            assert_eq!(get("corpse_nth", 9, "1").await.as_deref(), Some("32"));
            assert_eq!(get("corpse_nth", 9, "2").await.as_deref(), Some("0"));
        })
        .await;
    }

    #[tokio::test]
    async fn instance_ids_of_a_character_in_a_zone() {
        crate::itest::with_scratch(
            &[("zone", ""), ("instance_list", ""), ("instance_list_player", "")],
            |db| async move {
                db.raw(&format!(
                    "INSERT INTO {} (id, zoneidnumber, short_name, long_name) VALUES (1, 2, 'qeynos2', 'North Qeynos')",
                    db.t("zone")
                ))
                .await;
                db.raw(&format!(
                    "INSERT INTO {} (id, zone, version, start_time, duration) VALUES (11, 2, 0, 0, 0), (12, 2, 0, 0, 0), (13, 3, 0, 0, 0)",
                    db.t("instance_list")
                ))
                .await;
                db.raw(&format!(
                    "INSERT INTO {} (id, charid) VALUES (11, 9), (12, 9), (13, 9), (12, 8)",
                    db.t("instance_list_player")
                ))
                .await;
                let get = |id: u32, zone: &str| {
                    run(&db, DataCall::NameLookup { what: "instance_ids", id, name: zone.to_string() })
                };
                assert_eq!(get(9, "qeynos2").await.as_deref(), Some("11,12"));
                assert_eq!(get(8, "qeynos2").await.as_deref(), Some("12"));
                assert_eq!(get(9, "nowhere").await.as_deref(), Some(""));
            },
        )
        .await;
    }

    #[tokio::test]
    async fn graveyard_rows() {
        crate::itest::with_scratch(&[("graveyard", "")], |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (id, zone_id, x, y, z, heading) VALUES (3, 12, 1.5, 2.5, 3.5, 90)",
                db.t("graveyard")
            ))
            .await;
            let get = |id: u32| {
                run(
                    &db,
                    DataCall::NameLookup {
                        what: "graveyard",
                        id,
                        name: String::new(),
                    },
                )
            };
            assert_eq!(get(3).await.as_deref(), Some("12,1.5,2.5,3.5,90"));
            assert_eq!(get(4).await.as_deref(), Some("0,0,0,0,0"));
            assert_eq!(get(0).await.as_deref(), Some("0,0,0,0,0"));
        })
        .await;
    }

    #[tokio::test]
    async fn account_flags_age_and_auto_login_name() {
        crate::itest::with_scratch(&[("account_flags", ""), ("account", "")], |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (id, name, time_creation) VALUES (5, 'zzacct', 1000)",
                db.t("account")
            ))
            .await;
            let get = |what: &'static str, id: u32, name: &str| {
                run(
                    &db,
                    DataCall::NameLookup {
                        what,
                        id,
                        name: name.to_string(),
                    },
                )
            };
            assert_eq!(get("acct_flag_get", 5, "vip").await.as_deref(), Some(""));
            get("acct_flag_set", 5, "vip\u{1f}gold").await;
            get("acct_flag_set", 5, "alpha\u{1f}1").await;
            get("acct_flag_set", 5, "vip\u{1f}silver").await;
            assert_eq!(
                get("acct_flag_get", 5, "vip").await.as_deref(),
                Some("silver")
            );
            assert_eq!(
                get("acct_flags", 5, "").await.as_deref(),
                Some("alpha\u{1f}vip")
            );
            get("acct_flag_clear", 5, "alpha").await;
            assert_eq!(get("acct_flags", 5, "").await.as_deref(), Some("vip"));
            let age: i64 = get("acct_age", 5, "").await.unwrap().parse().unwrap();
            assert!(age > 1_000_000, "{age}");
            assert_eq!(
                get("acct_auto_login_set", 5, "Bob").await.as_deref(),
                Some("1")
            );
            assert_eq!(
                get("acct_auto_login_get", 5, "").await.as_deref(),
                Some("Bob")
            );
            assert_eq!(
                get("acct_auto_login_set", 6, "Bob").await.as_deref(),
                Some("0")
            );
        })
        .await;
    }

    #[tokio::test]
    async fn zone_long_names_currencies_and_corpse_counts() {
        crate::itest::with_scratch(
            &[("zone", ""), ("alternate_currency", ""), ("character_corpses", "")],
            |db| async move {
                db.raw(&format!(
                    "INSERT INTO {} (id, zoneidnumber, short_name, long_name) VALUES (1, 2, 'qeynos2', 'North Qeynos'), (2, 3, 'qeynos3', 'North Qeynos')",
                    db.t("zone")
                ))
                .await;
                db.raw(&format!(
                    "INSERT INTO {} (id, item_id) VALUES (4, 900)",
                    db.t("alternate_currency")
                ))
                .await;
                db.raw(&format!(
                    "INSERT INTO {} (id, charid, zone_id) VALUES (1, 9, 2), (2, 9, 2), (3, 9, 5)",
                    db.t("character_corpses")
                ))
                .await;
                let get = |what: &'static str, id: u32, name: &str| {
                    run(&db, DataCall::NameLookup { what, id, name: name.to_string() })
                };
                assert_eq!(get("zone_by_long_name_id", 0, "North Qeynos").await.as_deref(), Some("2"));
                assert_eq!(get("zone_by_long_name_short", 0, "North Qeynos").await.as_deref(), Some("qeynos2"));
                assert_eq!(get("zone_by_long_name_id", 0, "Nowhere").await.as_deref(), Some(""));
                assert_eq!(get("currency_id", 900, "").await.as_deref(), Some("4"));
                assert_eq!(get("currency_item_id", 4, "").await.as_deref(), Some("900"));
                assert_eq!(get("currency_id", 0, "").await.as_deref(), Some("0"));
                assert_eq!(get("currency_item_id", 5, "").await.as_deref(), Some("0"));
                assert_eq!(get("corpse_count_zone", 9, "2").await.as_deref(), Some("2"));
            },
        )
        .await;
    }

    #[tokio::test]
    async fn peq_zone_flags_are_set_once_listed_and_cleared() {
        crate::itest::with_scratch(&[("character_peqzone_flags", "")], |db| async move {
            let call = |what: &'static str, zone: &str| {
                run(
                    &db,
                    DataCall::NameLookup {
                        what,
                        id: 9,
                        name: zone.to_string(),
                    },
                )
            };
            assert_eq!(call("peq_flag_has", "5").await.as_deref(), Some("0"));
            call("peq_flag_set", "5").await;
            call("peq_flag_set", "5").await;
            call("peq_flag_set", "3").await;
            assert_eq!(call("peq_flag_has", "5").await.as_deref(), Some("1"));
            assert_eq!(call("peq_flags", "0").await.as_deref(), Some("3,5"));
            call("peq_flag_clear", "5").await;
            assert_eq!(call("peq_flags", "0").await.as_deref(), Some("3"));
        })
        .await;
    }

    #[tokio::test]
    async fn recipe_lookups_read_the_tradeskill_tables() {
        crate::itest::with_scratch(
            &[
                ("tradeskill_recipe", ""),
                ("tradeskill_recipe_entries", ""),
                ("char_recipe_list", ""),
            ],
            |db| async move {
                db.raw(&format!(
                    "INSERT INTO {} (id, name, tradeskill, skillneeded, trivial, nofail, replace_container, notes, must_learn, quest, enabled)                      VALUES (5, 'Tea', 1, 1, 1, 0, 0, '', 0, 0, 0)",
                    db.t("tradeskill_recipe")
                ))
                .await;
                db.raw(&format!(
                    "INSERT INTO {} (id, recipe_id, item_id, successcount, failcount, componentcount, salvagecount, iscontainer) VALUES                      (1, 5, 11, 0, 0, 2, 0, 0), (2, 5, 12, 1, 0, 0, 0, 0), (3, 5, 13, 0, 3, 0, 1, 0), (4, 5, 14, 0, 0, 0, 0, 1)",
                    db.t("tradeskill_recipe_entries")
                ))
                .await;
                db.raw(&format!(
                    "INSERT INTO {} (char_id, recipe_id, madecount) VALUES (9, 5, 7)",
                    db.t("char_recipe_list")
                ))
                .await;
                let get = |what: &'static str, id: u32, name: &str| {
                    run(&db, DataCall::NameLookup { what, id, name: name.to_string() })
                };
                assert_eq!(get("recipe_name", 5, "").await.as_deref(), Some("Tea"));
                assert_eq!(get("recipe_name", 6, "").await.as_deref(), Some(""));
                assert_eq!(get("recipe_items_component", 5, "").await.as_deref(), Some("11"));
                assert_eq!(get("recipe_items_success", 5, "").await.as_deref(), Some("12"));
                assert_eq!(get("recipe_items_container", 5, "").await.as_deref(), Some("14"));
                assert_eq!(get("recipe_items_fail", 6, "").await.as_deref(), Some(""));
                assert_eq!(get("recipe_count_fail", 5, "13").await.as_deref(), Some("3"));
                assert_eq!(get("recipe_count_salvage", 5, "13").await.as_deref(), Some("1"));
                assert_eq!(get("recipe_count_fail", 5, "99").await.as_deref(), Some("-1"), "no entry");
                assert_eq!(get("recipe_count_fail", 6, "13").await.as_deref(), Some("-1"), "no recipe");
                assert_eq!(get("recipe_made", 5, "9").await.as_deref(), Some("7"));
                assert_eq!(get("recipe_made", 5, "8").await.as_deref(), Some("0"));
                assert_eq!(get("recipe_learned", 5, "9").await.as_deref(), Some("1"));
                assert_eq!(get("recipe_learned", 5, "8").await.as_deref(), Some("0"));
                // the change is made and the answer is false, as upstream
                assert_eq!(get("recipe_enable", 5, "").await.as_deref(), Some("0"));
                let en = db
                    .raw(&format!("SELECT enabled FROM {} WHERE id = 5", db.t("tradeskill_recipe")))
                    .await;
                assert_eq!(cell(&en[0], 0).as_deref(), Some("1"));
                get("recipe_disable", 5, "").await;
                let en = db
                    .raw(&format!("SELECT enabled FROM {} WHERE id = 5", db.t("tradeskill_recipe")))
                    .await;
                assert_eq!(cell(&en[0], 0).as_deref(), Some("0"));
            },
        )
        .await;
    }

    #[tokio::test]
    async fn the_key_ring_adds_once_and_answers() {
        crate::itest::with_scratch(&[("keyring", "")], |db| async move {
            let chk = |item_id| {
                run(
                    &db,
                    DataCall::KeyRingCheck {
                        char_id: 55,
                        item_id,
                    },
                )
            };
            let add = |item_id| {
                run(
                    &db,
                    DataCall::KeyRingAdd {
                        char_id: 55,
                        item_id,
                    },
                )
            };
            assert_eq!(chk(11).await.as_deref(), Some("0"));
            assert_eq!(add(11).await.as_deref(), Some("1"));
            assert_eq!(chk(11).await.as_deref(), Some("1"));
            assert_eq!(add(11).await.as_deref(), Some("0"), "not twice");
            assert_eq!(add(0).await.as_deref(), Some("0"), "not item 0");
            assert_eq!(
                run(
                    &db,
                    DataCall::KeyRingCheck {
                        char_id: 56,
                        item_id: 11
                    }
                )
                .await
                .as_deref(),
                Some("0")
            );
            add(7).await;
            let list = |char_id| run(&db, DataCall::KeyRingList { char_id });
            assert_eq!(list(55).await.as_deref(), Some("7,11"), "ascending");
            run(
                &db,
                DataCall::KeyRingRemove {
                    char_id: 55,
                    item_id: 7,
                },
            )
            .await;
            assert_eq!(list(55).await.as_deref(), Some("11"));
            run(&db, DataCall::KeyRingClear { char_id: 55 }).await;
            assert_eq!(list(55).await.as_deref(), Some(""));
        })
        .await;
    }

    #[tokio::test]
    async fn alt_currency_value_reads_the_saved_balance_else_zero() {
        crate::itest::with_scratch(&[("character_alt_currency", "")], |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (char_id, currency_id, amount) VALUES (7, 4, 25)",
                db.t("character_alt_currency")
            ))
            .await;
            let get = |currency_id| {
                run(
                    &db,
                    DataCall::AltCurrencyValue {
                        char_id: 7,
                        currency_id,
                    },
                )
            };
            assert_eq!(get(4).await.as_deref(), Some("25"));
            assert_eq!(get(5).await.as_deref(), Some("0"));
        })
        .await;
    }

    /// `Group::AnyMemberHasDzLockout` / `Raid::AnyMemberHasDzLockout`: any member's unexpired saved lockout,
    /// in the zone or not; a raid's bots do not count.
    #[tokio::test]
    async fn group_and_raid_lockout_check_reads_every_members_rows() {
        crate::itest::with_scratch(
            &[
                ("character_expedition_lockouts", ""),
                ("group_id", ""),
                ("raid_members", ""),
            ],
            |db| async move {
                db.raw(&format!(
                    "INSERT INTO {} (character_id, expire_time, duration, from_expedition_uuid, expedition_name, event_name) \
                     VALUES (8, DATE_ADD(NOW(), INTERVAL 1 HOUR), 3600, 'u', 'Exp', 'Boss'), \
                     (9, DATE_SUB(NOW(), INTERVAL 1 HOUR), 3600, 'u', 'Exp', 'Old'), \
                     (10, DATE_ADD(NOW(), INTERVAL 1 HOUR), 3600, 'u', 'Exp', 'Boss')",
                    db.t("character_expedition_lockouts")
                ))
                .await;
                db.raw(&format!(
                    "INSERT INTO {} (group_id, name, character_id, bot_id, merc_id) VALUES \
                     (3, 'A', 7, 0, 0), (3, 'B', 8, 0, 0), (4, 'C', 9, 0, 0)",
                    db.t("group_id")
                ))
                .await;
                db.raw(&format!(
                    "INSERT INTO {} (raidid, charid, bot_id, groupid, _class, level, name, isgroupleader, israidleader, islooter, \
                     is_marker, is_assister, note) VALUES \
                     (5, 8, 0, 0, 1, 1, 'B', 0, 0, 0, 0, 0, ''), (6, 10, 1, 0, 1, 1, 'Bot', 0, 0, 0, 0, 0, '')",
                    db.t("raid_members")
                ))
                .await;
                let has = |raid: bool, id: u32, event: &str| {
                    let db = db.clone();
                    let event = event.to_string();
                    async move {
                        run(
                            &db,
                            DataCall::MembersHaveDzLockout {
                                raid,
                                id,
                                expedition: "Exp".into(),
                                event,
                            },
                        )
                        .await
                    }
                };
                assert_eq!(has(false, 3, "Boss").await.as_deref(), Some("1"));
                assert_eq!(has(false, 4, "Old").await.as_deref(), Some("0"), "expired");
                assert_eq!(has(true, 5, "Boss").await.as_deref(), Some("1"));
                assert_eq!(has(true, 6, "Boss").await.as_deref(), Some("0"), "a bot row");
            },
        )
        .await;
    }

    #[tokio::test]
    async fn expedition_lockout_check_reads_the_unexpired_character_rows() {
        crate::itest::with_scratch(&[("character_expedition_lockouts", "")], |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (character_id, expire_time, duration, from_expedition_uuid, expedition_name, event_name) \
                 VALUES (7, DATE_ADD(NOW(), INTERVAL 1 HOUR), 3600, 'u', 'Exp', 'Boss'), \
                 (7, DATE_SUB(NOW(), INTERVAL 1 HOUR), 3600, 'u', 'Exp', 'Old')",
                db.t("character_expedition_lockouts")
            ))
            .await;
            let has = |event: &str| {
                run(
                    &db,
                    DataCall::HasDzLockout {
                        char_id: 7,
                        expedition: "Exp".into(),
                        event: event.into(),
                    },
                )
            };
            assert_eq!(has("Boss").await.as_deref(), Some("1"));
            assert_eq!(has("Old").await.as_deref(), Some("0"), "expired");
            assert_eq!(has("Nope").await.as_deref(), Some("0"));
        })
        .await;
    }

    #[tokio::test]
    async fn recipes_are_learned_once() {
        crate::itest::with_scratch(
            &[("char_recipe_list", ""), ("tradeskill_recipe", "")],
            |db| async move {
                db.raw(&format!(
                    "INSERT INTO {} (id, name) VALUES (900001, 'Test Brew')",
                    db.t("tradeskill_recipe")
                ))
                .await;
                let learn = |recipe_id| {
                    run(
                        &db,
                        DataCall::LearnRecipe {
                            char_id: 7,
                            recipe_id,
                        },
                    )
                };
                assert_eq!(learn(900001).await.as_deref(), Some("Test Brew"));
                assert_eq!(learn(900001).await, None, "not twice");
                assert_eq!(learn(900002).await, None, "unknown recipe");
                let rows = db
                    .raw(&format!(
                        "SELECT COUNT(*) FROM {}",
                        db.t("char_recipe_list")
                    ))
                    .await;
                assert_eq!(cell(&rows[0], 0).as_deref(), Some("1"));
            },
        )
        .await;
    }

    #[tokio::test]
    async fn name_lookups_read_one_row_or_nothing() {
        crate::itest::with_scratch(
            &[
                ("character_data", ""),
                ("guild_members", ""),
                ("guilds", ""),
                ("group_id", ""),
                ("raid_members", ""),
                ("npc_types", ""),
            ],
            |db| async move {
                let ins = |t: &str, cols: &str, vals: &str| {
                    format!("INSERT INTO {} ({cols}) VALUES ({vals})", db.t(t))
                };
                db.raw(&ins("character_data", "id, name", "7, 'Bob'")).await;
                db.raw(&ins(
                    "guild_members",
                    "char_id, guild_id, `rank`, tribute_enable, total_tribute, last_tribute, banker, public_note, alt",
                    "7, 3, 0, 0, 0, 0, 0, '', 0",
                ))
                .await;
                db.raw(&ins(
                    "guilds",
                    "id, name, leader, minstatus, motd, tribute, motd_setter, channel, url, favor",
                    "3, 'The Guild', 0, 0, '', 0, '', '', '', 0",
                ))
                .await;
                db.raw(&ins("group_id", "group_id, character_id", "11, 7"))
                    .await;
                db.raw(&ins("raid_members", "raidid, charid", "21, 7"))
                    .await;
                db.raw(&ins("npc_types", "id, name", "5, 'a_gnoll02'"))
                    .await;
                let get = |what: &'static str, id: u32, name: &str| {
                    run(
                        &db,
                        DataCall::NameLookup {
                            what,
                            id,
                            name: name.into(),
                        },
                    )
                };
                assert_eq!(get("char_name", 7, "").await.as_deref(), Some("Bob"));
                assert_eq!(get("char_id", 0, "Bob").await.as_deref(), Some("7"));
                assert_eq!(get("char_id", 0, "Nobody").await, None);
                assert_eq!(get("guild_id", 7, "").await.as_deref(), Some("3"));
                assert_eq!(get("guild_name", 3, "").await.as_deref(), Some("The Guild"));
                assert_eq!(
                    get("guild_name", 99, "").await.as_deref(),
                    Some("Invalid Guild")
                );
                assert_eq!(get("guild_name", u32::MAX, "").await, None);
                assert_eq!(get("group_id", 7, "").await.as_deref(), Some("11"));
                assert_eq!(get("raid_id", 7, "").await.as_deref(), Some("21"));
                assert_eq!(get("npc_name", 5, "").await.as_deref(), Some("a_gnoll02"));
                assert_eq!(
                    get("clean_npc_name", 5, "").await.as_deref(),
                    Some("a gnoll")
                );
                // a row twice is not a group: the C++ answers 0
                db.raw(&ins("group_id", "group_id, character_id", "12, 7"))
                    .await;
                assert_eq!(get("group_id", 7, "").await, None);
                assert_eq!(get("char_name", 0, "").await, None);
            },
        )
        .await;
    }

    #[tokio::test]
    async fn spawn_condition_get_reads_the_saved_value_else_the_default() {
        crate::itest::with_scratch(
            &[("spawn_condition_values", ""), ("spawn_conditions", "")],
            |db| async move {
                db.raw(&format!(
                    "INSERT INTO {} (zone, id, value) VALUES ('tz', 3, 4)",
                    db.t("spawn_conditions")
                ))
                .await;
                db.raw(&format!(
                    "INSERT INTO {} (zone, instance_id, id, value) VALUES ('tz', 0, 3, 1)",
                    db.t("spawn_condition_values")
                ))
                .await;
                let get = |zone: &str, instance: u32, condition: u16| {
                    run(
                        &db,
                        DataCall::SpawnConditionGet {
                            zone: zone.into(),
                            instance,
                            condition,
                        },
                    )
                };
                assert_eq!(get("tz", 0, 3).await.as_deref(), Some("1"));
                // no saved value for the instance: the condition's default
                assert_eq!(get("tz", 7, 3).await.as_deref(), Some("4"));
                assert_eq!(get("tz", 0, 9).await.as_deref(), Some("0"));
            },
        )
        .await;
    }

    #[tokio::test]
    async fn item_name_reads_the_items_table() {
        crate::itest::with_scratch(&[("items", "")], |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (id, Name, loregroup) VALUES (900001, 'Test Blade', 5)",
                db.t("items")
            ))
            .await;
            let name = run(&db, DataCall::ItemName { item_id: 900001 }).await;
            assert_eq!(name.as_deref(), Some("Test Blade"));
            assert_eq!(run(&db, DataCall::ItemName { item_id: 1 }).await, None);
        })
        .await;
    }
}

#[cfg(test)]
mod parcel_tests {
    use super::*;

    /// `eq.send_parcel` (lua_send_parcel): a row for a character by name or by id in the next free slot, nothing for
    /// a name nobody has or a full mailbox; the answer is "slot", a tab and the name.
    #[tokio::test]
    async fn a_parcel_row_is_written_for_a_named_or_numbered_character() {
        crate::itest::with_scratch(
            &[
                (
                    "character_data",
                    "id IN (SELECT m FROM (SELECT MIN(id) AS m FROM character_data WHERE name <> '') t)",
                ),
                ("character_parcels", "id < 0"),
            ],
            |db| async move {
                let rows = db
                    .raw(&format!("SELECT id, name FROM {}", db.t("character_data")))
                    .await;
                let Some(r) = rows.first() else {
                    eprintln!("the test database has no character: skipped");
                    return;
                };
                let (id, name) = (cell(r, 0).unwrap().parse::<u32>().unwrap(), cell(r, 1).unwrap());
                let send = |who: &str, char_id: u32| {
                    run(
                        &db,
                        DataCall::ParcelInsert {
                            name: who.into(),
                            character_id: char_id,
                            item_id: 1425,
                            quantity: 3,
                            augments: [0, 7, 0, 0, 0, 0],
                            from_name: "Sender".into(),
                            note: "a note".into(),
                            max_items: 2,
                        },
                    )
                };
                assert_eq!(send(&name, 0).await, Some(format!("1\t{name}")));
                assert_eq!(send("", id).await, Some(format!("2\t{name}")), "by id");
                assert_eq!(send(&name, 0).await, None, "the mailbox holds 2");
                assert_eq!(send("Nobodyhere", 0).await, None, "no such character");
                assert_eq!(send("", 4_000_000_000).await, None, "no such id");
                let row = db
                    .raw(&format!(
                        "SELECT item_id, quantity, aug_slot_2, from_name, note, slot_id FROM {} ORDER BY slot_id LIMIT 1",
                        db.t("character_parcels")
                    ))
                    .await;
                let row = &row[0];
                let cells: Vec<String> = (0..6).map(|i| cell(row, i).unwrap_or_default()).collect();
                assert_eq!(cells, ["1425", "3", "7", "Sender", "a note", "1"]);
            },
        )
        .await;
    }
}
