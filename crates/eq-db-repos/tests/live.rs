//! Live tests against the local peq database. Writes go only to `zz_<pid>_rusteqdb_*` copies
//! (CREATE TABLE ... LIKE <real>), dropped after each use even when the check fails; real
//! tables are only SELECTed. Skips (passes with a note) when the config or database is missing.
//!
//! The tables are upstream's. A table the database lacks, or whose real copy lacks an upstream
//! column (a database at an older schema version), is tested on a scratch table made from the
//! entity's own columns instead (`create_vanilla`); real tables are never altered.

use std::fmt::Debug;
use std::future::Future;

use eq_db_repos::{Entity, Repo, conn};
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Pool, Row, Value};

#[path = "live/zone_extensions.rs"]
mod zone_extensions;

fn config() -> String {
    format!(
        "{}/eqemu_config.json",
        std::env::var("EQEMU_SERVER_DIR").unwrap_or_else(|_| "<EQEMU_SERVER_DIR unset>".into())
    )
}
fn scratch_prefix() -> String {
    format!("zz_{}_rusteqdb_", std::process::id())
}

static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn zz(t: &str) -> String {
    format!("{}{t}", scratch_prefix())
}

async fn pool() -> Option<Pool> {
    pool_with(None).await
}

/// `charset`: an explicit `SET NAMES` instead of the crate default (the global hook is left alone,
/// the tests run in parallel).
async fn pool_with(charset: Option<&str>) -> Option<Pool> {
    let Ok(mut opts) = conn::opts_from_eqemu_config(&config()) else {
        eprintln!("no {}, skipping live test", config());
        return None;
    };
    if let Some(cs) = charset {
        opts = opts.setup(vec![format!("SET NAMES {cs}")]);
    }
    let pool = Pool::new(opts);
    match pool.get_conn().await {
        Ok(_) => Some(pool),
        Err(_) => {
            eprintln!("database not reachable, skipping live test");
            None
        }
    }
}

async fn create_vanilla_by_table_name(c: &mut Conn, t: &str) -> Result<bool, mysql_async::Error> {
    macro_rules! try_vanilla {
        ($($entity:path),* $(,)?) => {
            $(
                if <$entity>::TABLE == t {
                    create_vanilla::<$entity>(c).await?;
                    return Ok(true);
                }
            )*
        };
    }
    try_vanilla!(
        eq_db_repos::tables::account_flags::AccountFlags,
        eq_db_repos::tables::adventure_stats::AdventureStats,
        eq_db_repos::tables::bot_data::BotData,
        eq_db_repos::tables::bot_inspect_messages::BotInspectMessages,
        eq_db_repos::tables::bot_inventories::BotInventories,
        eq_db_repos::tables::bot_spell_settings::BotSpellSettings,
        eq_db_repos::tables::char_recipe_list::CharRecipeList,
        eq_db_repos::tables::character_corpses::CharacterCorpses,
        eq_db_repos::tables::character_evolving_items::CharacterEvolvingItems,
        eq_db_repos::tables::character_parcels::CharacterParcels,
        eq_db_repos::tables::command_subsettings::CommandSubsettings,
        eq_db_repos::tables::inventory_snapshots::InventorySnapshots,
        eq_db_repos::tables::merc_stance_entries::MercStanceEntries,
        eq_db_repos::tables::merc_subtypes::MercSubtypes,
        eq_db_repos::tables::mercs::Mercs,
        eq_db_repos::tables::character_buffs::CharacterBuffs,
        eq_db_repos::tables::character_spells::CharacterSpells,
        eq_db_repos::tables::character_memmed_spells::CharacterMemmedSpells,
        eq_db_repos::tables::merchantlist::Merchantlist,
        eq_db_repos::tables::loottable_entries::LoottableEntries,
        eq_db_repos::tables::lootdrop_entries::LootdropEntries,
        eq_db_repos::tables::aa_ability::AaAbility,
        eq_db_repos::tables::aa_ranks::AaRanks,
        eq_db_repos::tables::character_alternate_abilities::CharacterAlternateAbilities,
        eq_db_repos::tables::tasks::Tasks,
        eq_db_repos::tables::task_activities::TaskActivities,
        eq_db_repos::tables::character_tasks::CharacterTasks,
        eq_db_repos::tables::faction_list::FactionList,
        eq_db_repos::tables::faction_values::FactionValues,
        eq_db_repos::tables::pets::Pets,
        eq_db_repos::tables::base_data::BaseData,
        eq_db_repos::tables::db_str::DbStr,
        eq_db_repos::tables::character_peqzone_flags::CharacterPeqzoneFlags,
    );
    Ok(false)
}

async fn check_and_fix_vanilla(c: &mut Conn, t: &str) -> Result<bool, mysql_async::Error> {
    macro_rules! check_vanilla {
        ($($entity:path),* $(,)?) => {
            $(
                if <$entity>::TABLE == t {
                    let missing = missing_columns::<$entity>(c).await?;
                    if !missing.is_empty() {
                        create_vanilla::<$entity>(c).await?;
                        return Ok(true);
                    }
                }
            )*
        };
    }
    check_vanilla!(
        eq_db_repos::tables::character_parcels::CharacterParcels,
        eq_db_repos::tables::character_evolving_items::CharacterEvolvingItems,
        eq_db_repos::tables::merc_subtypes::MercSubtypes,
        eq_db_repos::tables::mercs::Mercs,
        eq_db_repos::tables::bot_inspect_messages::BotInspectMessages,
        eq_db_repos::tables::bot_inventories::BotInventories,
        eq_db_repos::tables::bot_spell_settings::BotSpellSettings,
        eq_db_repos::tables::character_buffs::CharacterBuffs,
        eq_db_repos::tables::character_spells::CharacterSpells,
        eq_db_repos::tables::character_memmed_spells::CharacterMemmedSpells,
        eq_db_repos::tables::merchantlist::Merchantlist,
        eq_db_repos::tables::loottable_entries::LoottableEntries,
        eq_db_repos::tables::lootdrop_entries::LootdropEntries,
        eq_db_repos::tables::aa_ability::AaAbility,
        eq_db_repos::tables::aa_ranks::AaRanks,
        eq_db_repos::tables::character_alternate_abilities::CharacterAlternateAbilities,
        eq_db_repos::tables::tasks::Tasks,
        eq_db_repos::tables::task_activities::TaskActivities,
        eq_db_repos::tables::character_tasks::CharacterTasks,
        eq_db_repos::tables::faction_list::FactionList,
        eq_db_repos::tables::faction_values::FactionValues,
        eq_db_repos::tables::pets::Pets,
        eq_db_repos::tables::base_data::BaseData,
        eq_db_repos::tables::db_str::DbStr,
        eq_db_repos::tables::character_peqzone_flags::CharacterPeqzoneFlags,
    );
    Ok(false)
}

async fn create(c: &mut Conn, t: &str) -> Result<(), mysql_async::Error> {
    let z = zz(t);
    c.query_drop(format!("DROP TABLE IF EXISTS {z}")).await?;
    match c.query_drop(format!("CREATE TABLE {z} LIKE {t}")).await {
        Ok(_) => {
            check_and_fix_vanilla(c, t).await?;
            Ok(())
        }
        Err(e) => {
            if create_vanilla_by_table_name(c, t).await? {
                Ok(())
            } else {
                Err(e)
            }
        }
    }
}

/// A scratch table with exactly the entity's columns (types from `Ty`), for a table the
/// database lacks or has at an older schema.
async fn create_vanilla<T: Entity>(c: &mut Conn) -> Result<(), mysql_async::Error> {
    use eq_db_repos::Ty;
    let cols: Vec<String> = T::COLUMNS
        .iter()
        .map(|col| {
            let ty = match col.ty {
                Ty::I8 => "tinyint",
                Ty::I16 => "smallint",
                Ty::I32 => "int",
                Ty::I64 => "bigint",
                Ty::U8 => "tinyint unsigned",
                Ty::U16 => "smallint unsigned",
                Ty::U32 => "int unsigned",
                Ty::U64 => "bigint unsigned",
                Ty::F32 | Ty::UF32 => "float",
                Ty::F64 | Ty::UF64 => "double",
                Ty::Time => "datetime NULL",
                Ty::Str => "text",
                Ty::Blob => "blob",
            };
            let ai = if col.auto_increment {
                " AUTO_INCREMENT UNIQUE"
            } else {
                ""
            };
            format!("{} {ty}{ai}", col.name)
        })
        .collect();
    let z = zz(T::TABLE);
    c.query_drop(format!("DROP TABLE IF EXISTS {z}")).await?;
    c.query_drop(format!(
        "CREATE TABLE {z} ({}, PRIMARY KEY ({}))",
        cols.join(", "),
        T::PRIMARY_KEY
    ))
    .await
}

/// The entity's columns the real table lacks (all of them when the table is missing).
async fn missing_columns<T: Entity>(c: &mut Conn) -> Result<Vec<&'static str>, mysql_async::Error> {
    let have: Vec<String> = c
        .exec(
            "SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
            (T::TABLE,),
        )
        .await?;
    Ok(T::COLUMNS
        .iter()
        .map(|col| col.name.trim_matches('`'))
        .filter(|n| !have.iter().any(|h| h == n))
        .collect())
}

async fn drop_scratch(c: &mut Conn, t: &str) {
    let z = zz(t);
    assert!(z.starts_with(&scratch_prefix()));
    c.query_drop(format!("DROP TABLE IF EXISTS {z}"))
        .await
        .expect("drop scratch table");
}

/// Copies of `tables` for the body; dropped afterwards even if the body panics.
async fn with_scratch<F, Fut>(tables: &[&str], body: F)
where
    F: FnOnce(Pool) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_scratch_charset(None, tables, body).await
}

async fn with_scratch_charset<F, Fut>(charset: Option<&str>, tables: &[&str], body: F)
where
    F: FnOnce(Pool) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let _g = LOCK.lock().await;
    let Some(pool) = pool_with(charset).await else {
        return;
    };
    let mut c = pool.get_conn().await.unwrap();
    for (i, t) in tables.iter().enumerate() {
        if let Err(e) = create(&mut c, t).await {
            for created in &tables[..i] {
                drop_scratch(&mut c, created).await;
            }
            panic!("create scratch for {t}: {e}");
        }
    }
    let res = tokio::spawn(body(pool.clone())).await;
    for t in tables {
        drop_scratch(&mut c, t).await;
    }
    drop(c);
    pool.disconnect().await.ok();
    if let Err(e) = res {
        std::panic::resume_unwind(e.into_panic());
    }
}

enum Outcome {
    /// no real row; NewEntity round-tripped instead (Err = why it could not be)
    Empty(Result<(), String>),
    /// the real table is missing or lacks these upstream columns; NewEntity round-tripped
    /// on a `create_vanilla` table instead
    Vanilla(Vec<&'static str>, Result<(), String>),
    /// raw columns that changed through decode/encode (C++ semantics, e.g. NULL -> default)
    Ok(Vec<String>),
    Fail(String),
}

fn diff_columns<T: Entity>(a: &[Value], b: &[Value]) -> Vec<String> {
    T::COLUMNS
        .iter()
        .zip(a.iter().zip(b))
        .filter(|(_, (x, y))| x != y)
        .map(|(c, (x, _))| {
            if *x == Value::NULL {
                format!("{} (was NULL)", c.name)
            } else {
                c.name.to_string()
            }
        })
        .collect()
}

/// An empty table: NewEntity -> ReplaceOne -> read back. A time of 0 is written as NULL (C++
/// semantics), and an auto_increment key of 0 gets a new value.
async fn round_trip_default<T: Entity + PartialEq + Debug>(
    c: &mut Conn,
    vanilla: bool,
) -> Result<(), String> {
    if vanilla {
        create_vanilla::<T>(c).await
    } else {
        create(c, T::TABLE).await
    }
    .map_err(|e| format!("create: {e}"))?;
    let s = Repo::<T>::with_table(zz(T::TABLE));
    let e = T::default();
    let res = async {
        s.replace_one(c, &e).await?;
        s.all(c).await
    }
    .await;
    drop_scratch(c, T::TABLE).await;
    let back = res.map_err(|e| format!("{e}"))?;
    let [b] = &back[..] else {
        return Err(format!("{} rows back", back.len()));
    };
    let bad: Vec<String> = T::COLUMNS
        .iter()
        .zip(e.values().iter().zip(b.values()))
        .filter(|(c, (x, y))| match c.ty {
            // sent NULL: a nullable column reads back -1, a NOT NULL timestamp gets NOW()
            eq_db_repos::Ty::Time if **x == Value::NULL => false,
            _ if c.auto_increment => false,
            _ => *x != y,
        })
        .map(|(c, _)| c.name.to_string())
        .collect();
    if bad.is_empty() {
        Ok(())
    } else {
        Err(format!("changed columns {bad:?}"))
    }
}

/// First real row -> struct -> ReplaceOne into a scratch copy -> read back: same struct, and
/// the raw stored row compared with the original.
async fn round_trip<T: Entity + PartialEq + Debug>(c: &mut Conn) -> Outcome {
    match missing_columns::<T>(c).await {
        Err(e) => return Outcome::Fail(format!("information_schema: {e}")),
        Ok(m) if !m.is_empty() => {
            let r = round_trip_default::<T>(c, true).await;
            return Outcome::Vanilla(m, r);
        }
        Ok(_) => {}
    }
    let real = Repo::<T>::new();
    let rows = match real.get_where(c, "1 = 1 LIMIT 1").await {
        Ok(r) => r,
        Err(e) => return Outcome::Fail(format!("select: {e}")),
    };
    let Some(first) = rows.into_iter().next() else {
        return Outcome::Empty(round_trip_default::<T>(c, false).await);
    };
    if let Err(e) = create(c, T::TABLE).await {
        return Outcome::Fail(format!("create: {e}"));
    }
    let s = Repo::<T>::with_table(zz(T::TABLE));
    let res: Result<_, mysql_async::Error> = async {
        s.replace_one(c, &first).await?;
        let back = s.all(c).await?;
        let raw_real: Vec<Row> = c
            .query(format!("SELECT * FROM {} LIMIT 1", T::TABLE))
            .await?;
        let raw_zz: Vec<Row> = c.query(format!("SELECT * FROM {}", zz(T::TABLE))).await?;
        Ok((back, raw_real, raw_zz))
    }
    .await;
    drop_scratch(c, T::TABLE).await;
    match res {
        Err(e) => Outcome::Fail(format!("write/read: {e}")),
        Ok((back, _, _)) if back.len() != 1 => Outcome::Fail(format!("{} rows back", back.len())),
        Ok((back, _, _)) if back[0] != first => Outcome::Fail(format!(
            "changed columns {:?}",
            diff_columns::<T>(&first.values(), &back[0].values())
        )),
        Ok((_, a, b)) => Outcome::Ok(diff_columns::<T>(
            &a[0].clone().unwrap(),
            &b[0].clone().unwrap(),
        )),
    }
}

#[tokio::test]
async fn every_table_round_trips_its_first_real_row() {
    let _g = LOCK.lock().await;
    let Some(pool) = pool().await else { return };
    let mut c = pool.get_conn().await.unwrap();
    let (mut ok, mut empty, mut vanilla, mut lossy, mut fails, mut empty_fail) = (
        0,
        0,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::<String>::new(),
    );
    macro_rules! each {
        ($($t:path),* $(,)?) => {$(
            match round_trip::<$t>(&mut c).await {
                Outcome::Empty(r) => {
                    empty += 1;
                    if let Err(e) = r {
                        empty_fail.push(format!("{}: {e}", <$t as Entity>::TABLE));
                    }
                }
                Outcome::Ok(d) => {
                    ok += 1;
                    if !d.is_empty() {
                        lossy.push(format!("{}: {d:?}", <$t as Entity>::TABLE));
                    }
                }
                Outcome::Vanilla(m, r) => match r {
                    Ok(()) => vanilla.push(format!("{}: {m:?}", <$t as Entity>::TABLE)),
                    Err(e) => fails.push(format!("{} (scratch vanilla schema): {e}", <$t as Entity>::TABLE)),
                },
                Outcome::Fail(e) => fails.push(format!("{}: {e}", <$t as Entity>::TABLE)),
            }
        )*};
    }
    eq_db_repos::all_tables!(each);
    for l in &lossy {
        eprintln!("stored row differs from the original in: {l}");
    }
    for f in &empty_fail {
        eprintln!("NewEntity could not round-trip: {f}");
    }
    for v in &vanilla {
        eprintln!("database lacks the table or these columns, scratch vanilla schema used: {v}");
    }
    for f in &fails {
        eprintln!("FAIL {f}");
    }
    eprintln!(
        "round trip: {ok} tables ok ({} with a raw difference), {} on a scratch vanilla schema, {empty} empty (NewEntity round-tripped in {}), {} failed",
        lossy.len(),
        vanilla.len(),
        empty - empty_fail.len(),
        fails.len()
    );
    let left: Vec<Row> =
        c.exec("SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND LOCATE(?, TABLE_NAME) = 1", (scratch_prefix(),)).await.unwrap();
    assert!(left.is_empty(), "scratch tables left behind");
    assert!(fails.is_empty());
}

use eq_db_repos::tables::account::Account;
use eq_db_repos::tables::character_data::CharacterData;
use eq_db_repos::tables::chatchannels::Chatchannels;
use eq_db_repos::tables::group_leaders::GroupLeaders;
use eq_db_repos::tables::items::Items;
use eq_db_repos::tables::login_accounts::LoginAccounts;
use eq_db_repos::tables::login_server_admins::LoginServerAdmins;
use eq_db_repos::tables::login_world_servers::LoginWorldServers;
use eq_db_repos::tables::mail::Mail;
use eq_db_repos::tables::player_event_logs::PlayerEventLogs;
use eq_db_repos::tables::rule_sets::RuleSets;
use eq_db_repos::tables::rule_values::RuleValues;
use eq_db_repos::tables::spells_new::SpellsNew;

fn chan(name: &str, minstatus: i32) -> Chatchannels {
    Chatchannels {
        name: name.into(),
        owner: "Bob".into(),
        minstatus,
        ..Default::default()
    }
}

async fn hex(c: &mut Conn, sql: String) -> String {
    let r: Option<String> = c.query_first(sql).await.unwrap();
    r.unwrap_or_default()
}

/// Every method of the base repository on a scratch chatchannels (auto_increment key).
#[tokio::test]
async fn every_method_on_a_scratch_table() {
    with_scratch(&["chatchannels"], |pool| async move {
        let mut c = pool.get_conn().await.unwrap();
        let r = Repo::<Chatchannels>::with_table(zz("chatchannels"));
        assert_eq!(r.count(&mut c, "").await.unwrap(), 0);
        assert_eq!(r.get_max_id(&mut c).await.unwrap(), 0);

        let a = r.insert_one(&mut c, chan("a", 0)).await.unwrap();
        assert!(a.id > 0);
        assert_eq!(r.find_one(&mut c, a.id).await.unwrap(), a);
        assert_eq!(
            r.insert_many(&mut c, &[chan("b", 1), chan("c", 2)])
                .await
                .unwrap(),
            2
        );
        assert_eq!(r.insert_many(&mut c, &[]).await.unwrap(), 0);
        let all = r.all(&mut c).await.unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(r.get_entity(&all, a.id), a);
        assert_eq!(
            r.get_where(&mut c, "minstatus > 0 ORDER BY id")
                .await
                .unwrap()
                .len(),
            2
        );
        assert_eq!(r.count(&mut c, "minstatus > 0").await.unwrap(), 2);
        assert_eq!(
            r.get_max_id(&mut c).await.unwrap(),
            all.iter().map(|e| e.id).max().unwrap() as i64
        );

        let mut a2 = a.clone();
        a2.password = "pw".into();
        assert_eq!(r.update_one(&mut c, &a2).await.unwrap(), 1);
        // CLIENT_FOUND_ROWS: an update that changes nothing still counts the matched row
        assert_eq!(r.update_one(&mut c, &a2).await.unwrap(), 1);
        assert_eq!(r.find_one(&mut c, a.id).await.unwrap().password, "pw");

        a2.minstatus = 9;
        assert_eq!(r.replace_one(&mut c, &a2).await.unwrap(), 2); // delete + insert
        let mut d = chan("d", 0);
        d.id = 1000;
        assert_eq!(r.replace_many(&mut c, &[a2.clone(), d]).await.unwrap(), 3);
        assert_eq!(r.find_one(&mut c, 1000).await.unwrap().name, "d");

        assert_eq!(r.delete_one(&mut c, a.id).await.unwrap(), 1);
        assert_eq!(
            r.find_one(&mut c, a.id).await.unwrap(),
            Chatchannels::default()
        );
        assert_eq!(r.delete_where(&mut c, "name = 'b'").await.unwrap(), 1);
        assert_eq!(r.count(&mut c, "").await.unwrap(), 2);
        r.truncate(&mut c).await.unwrap();
        assert_eq!(r.count(&mut c, "").await.unwrap(), 0);

        // more rows than one prepared statement can bind (65535 placeholders / 5 columns)
        let many: Vec<Chatchannels> = (0..14000).map(|i| chan(&format!("n{i}"), i)).collect();
        assert_eq!(r.insert_many(&mut c, &many).await.unwrap(), 14000);
        assert_eq!(r.count(&mut c, "").await.unwrap(), 14000);
    })
    .await;
}

/// The latin1 option (a fork on libmariadb 3.1): a cp1252 byte (0x92) and a latin1 one (0xE9) are
/// stored as those single bytes in a latin1 table, and as their UTF-8 chars in a utf8mb4 table; both
/// read back unchanged. Blobs keep every byte, quotes and NULs included.
#[tokio::test]
async fn charset_and_blob_bytes() {
    with_scratch_charset(
        Some("latin1"),
        &["chatchannels", "player_event_logs", "group_leaders"],
        |pool| async move {
            let mut c = pool.get_conn().await.unwrap();
            let name = eq_db_repos::latin1_decode(b"Rusty\x92s caf\xe9");
            let r = Repo::<Chatchannels>::with_table(zz("chatchannels"));
            let e = r.insert_one(&mut c, chan(&name, 0)).await.unwrap();
            assert_eq!(r.find_one(&mut c, e.id).await.unwrap().name, name);
            let h = hex(
                &mut c,
                format!(
                    "SELECT HEX(name) FROM {} WHERE id = {}",
                    zz("chatchannels"),
                    e.id
                ),
            )
            .await;
            assert_eq!(h, "5275737479927320636166E9");
            let w = r
                .get_where(&mut c, &format!("name = '{}'", eq_db_repos::escape(&name)))
                .await
                .unwrap();
            assert_eq!(w.len(), 1, "raw WHERE text is sent as latin1 bytes too");

            let p = Repo::<PlayerEventLogs>::with_table(zz("player_event_logs"));
            // event_data has a JSON CHECK constraint
            let ev = PlayerEventLogs {
                event_data: format!("{{\"n\":\"{name}\"}}"),
                x: 1.25,
                created_at: 1_700_000_000,
                ..Default::default()
            };
            let ev = p.insert_one(&mut c, ev).await.unwrap();
            assert_eq!(p.find_one(&mut c, ev.id).await.unwrap(), ev);
            // stored as UTF-8: 0x92 -> U+2019 (E2 80 99), 0xE9 -> U+00E9 (C3 A9)
            let h = hex(
                &mut c,
                format!("SELECT HEX(event_data) FROM {}", zz("player_event_logs")),
            )
            .await;
            assert_eq!(h, "7B226E223A225275737479E280997320636166C3A9227D");
            // created_at 0 is written as NULL and reads back -1, as in the C++
            let ev0 = PlayerEventLogs {
                event_data: "{}".into(),
                ..Default::default()
            };
            let ev0 = p.insert_one(&mut c, ev0).await.unwrap();
            assert_eq!(p.find_one(&mut c, ev0.id).await.unwrap().created_at, -1);

            let g = Repo::<GroupLeaders>::with_table(zz("group_leaders"));
            let blob: Vec<u8> = vec![0, b'\'', b'\\', 0x92, 0xff, b'"'];
            let l = GroupLeaders {
                gid: 5,
                leadershipaa: blob.clone(),
                mentoree: "m".into(),
                ..Default::default()
            };
            g.insert_one(&mut c, l).await.unwrap();
            assert_eq!(g.find_one(&mut c, 5).await.unwrap().leadershipaa, blob);
        },
    )
    .await;
}

/// mail.from/to: the C++ leaves them unquoted (syntax error); the Rust backticks them.
#[tokio::test]
async fn reserved_word_columns_work() {
    with_scratch(&["mail"], |pool| async move {
        let mut c = pool.get_conn().await.unwrap();
        let r = Repo::<Mail>::with_table(zz("mail"));
        let m = Mail {
            charid: 7,
            from: "Al".into(),
            to: "Bob".into(),
            subject: "hi".into(),
            body: "x".into(),
            ..Default::default()
        };
        let m = r.insert_one(&mut c, m).await.unwrap();
        let mut back = r.get_where(&mut c, "`to` = 'Bob'").await.unwrap();
        assert_eq!(back.pop().unwrap(), m);
        let mut m2 = m.clone();
        m2.from = "Cy".into();
        assert_eq!(r.update_one(&mut c, &m2).await.unwrap(), 1);
        assert_eq!(r.find_one(&mut c, m.msgid).await.unwrap().from, "Cy");
    })
    .await;
}

/// The ported extensions, on scratch copies (writes) and real tables (reads only).
#[tokio::test]
async fn extensions() {
    use eq_db_repos::ext::login::{LoginAccountContext, LoginWorldContext};
    let tables = [
        "login_accounts",
        "login_world_servers",
        "login_server_admins",
        "rule_sets",
        "rule_values",
        "account",
        "character_data",
        "items",
    ];
    with_scratch(&tables, |pool| async move {
        let mut c = pool.get_conn().await.unwrap();
        let hash = |c: &LoginAccountContext| format!("hash:{}", c.password);

        let la = Repo::<LoginAccounts>::with_table(zz("login_accounts"));
        assert_eq!(la.get_free_id(&mut c, "local").await.unwrap(), 1);
        let ctx = LoginAccountContext {
            username: "bob".into(),
            password: "pw".into(),
            ..Default::default()
        };
        let a = la
            .create_account_from_context(&mut c, &ctx, hash)
            .await
            .unwrap();
        assert_eq!(
            (a.id, a.account_password.as_str(), a.account_email.as_str()),
            (1, "hash:pw", "local_creation")
        );
        assert_eq!(la.get_free_id(&mut c, "local").await.unwrap(), 2);
        assert_eq!(
            la.get_account_from_context(&mut c, &ctx).await.unwrap().id,
            1
        );
        let a = la
            .update_account_password(&mut c, a, "new", hash)
            .await
            .unwrap();
        assert_eq!(a.account_password, "hash:new");
        assert_eq!(
            la.find_one(&mut c, 1).await.unwrap().account_password,
            "hash:new"
        );

        let ws = Repo::<LoginWorldServers>::with_table(zz("login_world_servers"));
        let w = LoginWorldServers {
            long_name: "Long".into(),
            short_name: "S".into(),
            last_login_date: 1_700_000_000,
            ..Default::default()
        };
        let w = ws.insert_one(&mut c, w).await.unwrap();
        let wc = LoginWorldContext {
            long_name: "Long".into(),
            short_name: "S".into(),
            admin_id: 0,
        };
        assert_eq!(ws.get_from_world_context(&mut c, &wc).await.unwrap(), w);

        let ad = Repo::<LoginServerAdmins>::with_table(zz("login_server_admins"));
        let adm = LoginServerAdmins {
            account_name: "o'neil".into(),
            registration_date: 1_700_000_000,
            ..Default::default()
        };
        let adm = ad.insert_one(&mut c, adm).await.unwrap();
        assert_eq!(ad.get_by_name(&mut c, "o'neil").await.unwrap(), adm);

        let rs = Repo::<RuleSets>::with_table(zz("rule_sets"));
        let id = rs.create_new_rule_set(&mut c, "test's").await.unwrap();
        assert!(id > 0);
        assert_eq!(rs.get_rule_set_id(&mut c, "test's").await.unwrap(), id);
        assert_eq!(rs.get_rule_set_id(&mut c, "nope").await.unwrap(), -1);
        assert_eq!(rs.get_rule_set_name(&mut c, id).await.unwrap(), "test's");

        let rv = Repo::<RuleValues>::with_table(zz("rule_values"));
        let rules = vec![
            (id, "A:B".to_string(), "1".to_string(), "n".to_string()),
            (id, "A:C".to_string(), "x'y".to_string(), String::new()),
        ];
        assert_eq!(rv.inject_rules(&mut c, &rules).await.unwrap(), 2);
        assert_eq!(rv.get_rule_names(&mut c, id).await.unwrap(), ["A:B", "A:C"]);
        assert_eq!(rv.get_grouped_rules(&mut c).await.unwrap().len(), 2);
        assert_eq!(
            rv.update_rule_note(&mut c, id, "A:B", "note")
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            rv.get_where(&mut c, "rule_name = 'A:B'").await.unwrap()[0].notes,
            "note"
        );
        assert_eq!(
            rv.get_where(&mut c, "rule_name = 'A:C'").await.unwrap()[0].rule_value,
            "x'y"
        );
        assert_eq!(
            rv.delete_orphaned_rules(&mut c, &["A:C".into()])
                .await
                .unwrap(),
            1
        );

        let ac = Repo::<Account>::with_table(zz("account"));
        let acct = ac
            .insert_one(
                &mut c,
                Account {
                    name: "acct".into(),
                    status: 80,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let aid = acct.id as u32;
        assert_eq!(ac.get_account_status(&mut c, aid).await.unwrap(), 80);
        assert_eq!(ac.get_account_status(&mut c, 99999).await.unwrap(), 0);
        let mut susp = ac.find_one(&mut c, acct.id).await.unwrap();
        susp.suspendeduntil = eq_db_repos::now() + 3600;
        ac.update_one(&mut c, &susp).await.unwrap();
        assert_eq!(ac.get_account_status(&mut c, aid).await.unwrap(), -1);
        assert_eq!(ac.update_password(&mut c, aid, "p'w").await.unwrap(), 1);
        assert!(
            ac.set_auto_login_character_name_by_account_id(&mut c, aid, "Bob")
                .await
                .unwrap()
        );
        assert_eq!(
            ac.get_auto_login_character_name_by_account_id(&mut c, aid)
                .await
                .unwrap(),
            "Bob"
        );

        let cd = Repo::<CharacterData>::with_table(zz("character_data"));
        let ch = CharacterData {
            account_id: 4,
            name: "Zed".into(),
            last_login: eq_db_repos::now() as u32 - 100,
            ..Default::default()
        };
        let ch = cd.insert_one(&mut c, ch).await.unwrap();
        let ch = cd.find_one(&mut c, ch.id).await.unwrap();
        assert_eq!(cd.find_by_name(&mut c, "Zed").await.unwrap(), ch);
        assert_eq!(
            cd.get_character_ids_by_account_id(&mut c, 4).await.unwrap(),
            [ch.id]
        );
        let secs = cd
            .get_seconds_since_last_login(&mut c, "Zed")
            .await
            .unwrap();
        assert!((100..200).contains(&secs), "{secs}");
        // read-only on the real character_data / instance_list
        let counts = Repo::<CharacterData>::new()
            .get_instance_zone_player_counts(&mut c, 202)
            .await
            .unwrap();
        assert_eq!(counts[0].zone_id, 202);

        let it = Repo::<Items>::with_table(zz("items"));
        let sword = Items {
            id: 1001,
            Name: "Rusty Sword".into(),
            icon: 500,
            ..Default::default()
        };
        it.insert_one(&mut c, sword).await.unwrap();
        assert_eq!(
            it.get_item_ids_by_search_criteria(&mut c, "rusty", 0)
                .await
                .unwrap(),
            [1001]
        );
        let bz = it
            .get_items_for_bazaar_search(&mut c, &["1001".into()], "Sword", "ac", "1 = 1", 10)
            .await
            .unwrap();
        assert_eq!(
            (bz[&1001].name.as_str(), bz[&1001].icon),
            ("Rusty Sword", 500)
        );

        // read-only on the real spells_new: one '^'-joined line per spell
        let sp = Repo::<SpellsNew>::new();
        let lines = sp.get_spell_file_lines(&mut c).await.unwrap();
        assert_eq!(lines.len() as i64, sp.count(&mut c, "").await.unwrap());
        assert!(lines.iter().all(|l| l.split('^').count() > 150));
    })
    .await;
}

/// Upstream's default is utf8mb4 (DBcore sets no charset, libmariadb 3.4 talks utf8mb4).
#[tokio::test]
async fn default_charset_is_upstream_utf8mb4() {
    assert_eq!(conn::connection_charset(), "utf8mb4");
    let Some(pool) = pool().await else { return };
    let mut c = pool.get_conn().await.unwrap();
    let (cs, res): (String, String) = c
        .query_first("SELECT @@character_set_client, @@character_set_results")
        .await
        .unwrap()
        .unwrap();
    assert_eq!((cs.as_str(), res.as_str()), ("utf8mb4", "utf8mb4"));
    drop(c);
    pool.disconnect().await.ok();
}

/// The bytes each connection charset hands back for the same stored text, in a latin1 and a utf8mb4
/// column of a scratch table. Text is raw bytes in the program, so a latin1 `E9` arrives as `E9` on a
/// latin1 link and as the UTF-8 `C3 A9` on utf8mb4 (what an upstream zone puts in a spawn packet).
#[tokio::test]
async fn charset_bytes_per_connection_setting() {
    let _g = LOCK.lock().await;
    let (Some(u), Some(l)) = (
        pool_with(Some("utf8mb4")).await,
        pool_with(Some("latin1")).await,
    ) else {
        return;
    };
    let t = zz("charset");
    let (cu, cl) = (u.get_conn().await.unwrap(), l.get_conn().await.unwrap());
    let (mut cu, cl) = (cu, cl);
    cu.query_drop(format!("DROP TABLE IF EXISTS {t}"))
        .await
        .unwrap();
    cu.query_drop(format!(
        "CREATE TABLE {t} (id INT PRIMARY KEY, a VARCHAR(32) CHARACTER SET latin1, \
         b VARCHAR(32) CHARACTER SET utf8mb4)"
    ))
    .await
    .unwrap();
    let t2 = t.clone();
    let body = async move {
        let t = t2;
        let (mut cu, mut cl) = (cu, cl);
        async fn read(c: &mut Conn, t: &str, id: u32) -> (Vec<u8>, Vec<u8>) {
            let r: Vec<(Vec<u8>, Vec<u8>)> = c
                .query(format!("SELECT a, b FROM {t} WHERE id = {id}"))
                .await
                .unwrap();
            r.into_iter().next().unwrap()
        }
        // row 1 written on utf8mb4: e-acute and a curly quote; b also holds U+4E2D
        cu.query_drop(format!(
            "INSERT INTO {t} VALUES (1, 'Gu\u{e9}rd\u{2019}s', 'Gu\u{e9}rd\u{2019}s\u{4e2d}')"
        ))
        .await
        .unwrap();
        // utf8mb4 link: both columns come back as UTF-8 (the latin1 column is converted)
        let (a, b) = read(&mut cu, &t, 1).await;
        assert_eq!(a, b"Gu\xc3\xa9rd\xe2\x80\x99s");
        assert_eq!(b, b"Gu\xc3\xa9rd\xe2\x80\x99s\xe4\xb8\xad");
        // latin1 link: e-acute is E9, the curly quote is cp1252 0x92, U+4E2D is unrepresentable
        let (a, b) = read(&mut cl, &t, 1).await;
        assert_eq!(a, b"Gu\xe9rd\x92s");
        assert_eq!(b, b"Gu\xe9rd\x92s?");
        // row 2 written on latin1 as single bytes: kept in the latin1 column, converted to UTF-8
        // in the utf8mb4 one
        cl.exec_drop(
            format!("INSERT INTO {t} VALUES (2, ?, ?)"),
            (b"Gu\xe9rd\x92s".to_vec(), b"Gu\xe9rd\x92s".to_vec()),
        )
        .await
        .unwrap();
        let (a, b) = read(&mut cl, &t, 2).await;
        assert_eq!(a, b"Gu\xe9rd\x92s");
        assert_eq!(b, b"Gu\xe9rd\x92s");
        let (a, b) = read(&mut cu, &t, 2).await;
        assert_eq!(a, b"Gu\xc3\xa9rd\xe2\x80\x99s");
        assert_eq!(b, b"Gu\xc3\xa9rd\xe2\x80\x99s");
        (cu, cl)
    };
    let res = tokio::spawn(body).await;
    match res {
        Ok((mut cu, cl)) => {
            cu.query_drop(format!("DROP TABLE IF EXISTS {t}"))
                .await
                .unwrap();
            drop((cu, cl));
        }
        Err(e) => {
            let mut c = u.get_conn().await.unwrap();
            c.query_drop(format!("DROP TABLE IF EXISTS {t}")).await.ok();
            std::panic::resume_unwind(e.into_panic());
        }
    }
    u.disconnect().await.ok();
    l.disconnect().await.ok();
}

/// Hostile strings go through `escape` and come back as the same value: nothing ends the literal early,
/// on a utf8mb4 and on a latin1 connection (a backslash before a quote, a trailing backslash, a stacked
/// statement, a comment, a LIKE wildcard).
#[tokio::test]
async fn escaped_hostile_strings_stay_one_literal() {
    let hostile = [
        "'; DROP TABLE x; --",
        "\\'; DROP TABLE x; --",
        "\\",
        "\\\\'",
        "a\\",
        "\" OR \"1\"=\"1",
        "x' OR '1'='1",
        "100%_\\%",
        "line\nbreak\r",
        "\u{e9}\u{ff}\\'",
    ];
    for charset in ["utf8mb4", "latin1"] {
        let Some(pool) = pool_with(Some(charset)).await else {
            return;
        };
        let mut c = pool.get_conn().await.unwrap();
        for s in hostile {
            // the query text is UTF-8 on the wire: on a latin1 link only ASCII reads back the same
            if charset == "latin1" && !s.is_ascii() {
                continue;
            }
            let sql = format!("SELECT '{}'", eq_db_repos::escape(s));
            let rows: Vec<Row> = c.query(sql).await.unwrap();
            assert_eq!(rows.len(), 1, "{charset}: {s:?}");
            let got = match rows[0].as_ref(0) {
                Some(Value::Bytes(b)) => b.clone(),
                other => panic!("{charset}: {s:?}: {other:?}"),
            };
            assert_eq!(got, s.as_bytes(), "{charset}: {s:?}");
        }
    }
}
