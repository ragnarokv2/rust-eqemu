//! The method set of `common/repositories/template/base_repository.template`, written once and
//! shared by every generated table.
//!
//! Reads (FindOne, All, GetWhere, Count, GetMaxId) send SQL text and decode the text-protocol row
//! exactly as the generated C++ does (`atoi`, `strtoul`, `strtof`, ... with the same NULL defaults).
//! Writes (InsertOne/Many, ReplaceOne/Many, UpdateOne) bind values as parameters instead of
//! escaping them into the text; [`Stmt::to_cpp_text`] renders the statement back into the exact
//! text the C++ builds, which is what the tests compare.

use std::borrow::Cow;
use std::marker::PhantomData;

use mysql_async::prelude::Queryable;
use mysql_async::{Row, Value};

use crate::{cparse, escape, latin1_decode, latin1_encode};

pub type R<T> = Result<T, mysql_async::Error>;

/// Placeholders allowed in one prepared statement; bigger Insert/ReplaceMany calls are split.
const MAX_PARAMS: usize = 65535;

/// Column type, as `translate_mysql_data_type_to_c` maps it, plus the read rule it implies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F32,
    /// float/decimal unsigned: the C++ keeps the default unless the value is > 0
    UF32,
    F64,
    /// double unsigned: the C++ generator emits no read for it, so it stays 0
    UF64,
    /// datetime/timestamp as unix seconds (time_t)
    Time,
    Str,
    Blob,
}

#[derive(Debug)]
pub struct Col {
    /// as it appears in SQL (backticked when it is a reserved word)
    pub name: &'static str,
    pub ty: Ty,
    pub auto_increment: bool,
}

pub trait Entity: Sized + Clone + Default + Send + Sync {
    const TABLE: &'static str;
    const PRIMARY_KEY: &'static str;
    const COLUMNS: &'static [Col];
    type Key: Copy + PartialEq + Into<Value> + std::fmt::Display + Send + Sync;
    /// FindOne/All/GetWhere row decode
    fn from_row(r: &Cells) -> Self;
    /// one bound value per column, in column order
    fn values(&self) -> Vec<Value>;
    fn key(&self) -> Self::Key;
    /// `e.<pk> = results.LastInsertedID()` (a uint32 in MySQLRequestResult)
    fn set_key(&mut self, insert_id: u64);
}

/// A text-protocol row, read with the C++ conversions. `d` is the NewEntity default.
pub struct Cells<'a>(pub &'a Row);

macro_rules! cells {
    ($($name:ident: $t:ty = $parse:ident;)*) => {
        $(pub fn $name(&self, i: usize, d: $t) -> $t {
            self.raw(i).map_or(d, |b| cparse::$parse(b) as $t)
        })*
    };
}

impl Cells<'_> {
    pub fn raw(&self, i: usize) -> Option<&[u8]> {
        match self.0.as_ref(i) {
            Some(Value::Bytes(b)) => Some(b),
            _ => None,
        }
    }
    cells! {
        i8: i8 = atoi; i16: i16 = atoi; i32: i32 = atoi; i64: i64 = strtoll;
        u8: u8 = strtoul; u16: u16 = strtoul; u32: u32 = strtoul; u64: u64 = strtoull;
        f32: f32 = strtof; f64: f64 = strtod;
    }
    pub fn uf32(&self, i: usize, d: f32) -> f32 {
        self.raw(i).map_or(d, |b| {
            Some(cparse::strtof(b)).filter(|v| *v > 0.0).unwrap_or(d)
        })
    }
    /// `strtoll(row[i] ? row[i] : "-1", nullptr, 10)`
    pub fn time(&self, i: usize) -> i64 {
        self.raw(i).map_or(-1, cparse::strtoll)
    }
    pub fn string(&self, i: usize, d: &str) -> String {
        self.raw(i).map_or_else(|| d.to_string(), latin1_decode)
    }
    pub fn blob(&self, i: usize, d: &[u8]) -> Vec<u8> {
        self.raw(i).unwrap_or(d).to_vec()
    }
}

/// `FROM_UNIXTIME(" + (t > 0 ? std::to_string(t) : "null") + ")"`
pub fn time(t: i64) -> Value {
    if t > 0 { Value::Int(t) } else { Value::NULL }
}

pub fn text(s: &str) -> Value {
    Value::Bytes(latin1_encode(s))
}

/// SQL with `?` placeholders and the values bound to them.
#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub sql: String,
    pub params: Vec<Value>,
}

impl Stmt {
    /// The statement as the C++ builds it: values inlined with `std::to_string` (`%f` for
    /// floats), strings quoted with `Strings::Escape`, NULL times as `null`.
    pub fn to_cpp_text(&self) -> String {
        let mut out = String::with_capacity(self.sql.len() * 2);
        let mut p = self.params.iter();
        for c in self.sql.chars() {
            if c != '?' {
                out.push(c);
                continue;
            }
            match p.next() {
                Some(Value::NULL) => out.push_str("null"),
                Some(Value::Int(v)) => out.push_str(&v.to_string()),
                Some(Value::UInt(v)) => out.push_str(&v.to_string()),
                Some(Value::Float(v)) => out.push_str(&format!("{:.6}", f64::from(*v))),
                Some(Value::Double(v)) => out.push_str(&format!("{v:.6}")),
                Some(Value::Bytes(b)) => {
                    out.push('\'');
                    out.push_str(&escape(&latin1_decode(b)));
                    out.push('\'');
                }
                Some(v) => out.push_str(&v.as_sql(false)),
                None => out.push('?'),
            }
        }
        out
    }
}

/// The repository for table type `T`. `Repo::<T>::new()` uses the real table name;
/// [`Repo::with_table`] points it at another table with the same schema (tests use zz_ copies).
pub struct Repo<T> {
    table: Cow<'static, str>,
    _t: PhantomData<fn() -> T>,
}

impl<T: Entity> Default for Repo<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Entity> Repo<T> {
    pub fn new() -> Self {
        Repo {
            table: Cow::Borrowed(T::TABLE),
            _t: PhantomData,
        }
    }

    pub fn with_table(table: impl Into<String>) -> Self {
        Repo {
            table: Cow::Owned(table.into()),
            _t: PhantomData,
        }
    }

    pub fn table_name(&self) -> &str {
        &self.table
    }

    pub fn primary_key(&self) -> &'static str {
        T::PRIMARY_KEY
    }

    pub fn columns(&self) -> Vec<&'static str> {
        T::COLUMNS.iter().map(|c| c.name).collect()
    }

    pub fn select_columns(&self) -> Vec<String> {
        T::COLUMNS
            .iter()
            .map(|c| {
                if c.ty == Ty::Time {
                    format!("UNIX_TIMESTAMP({})", c.name)
                } else {
                    c.name.to_string()
                }
            })
            .collect()
    }

    pub fn columns_raw(&self) -> String {
        self.columns().join(", ")
    }

    pub fn select_columns_raw(&self) -> String {
        self.select_columns().join(", ")
    }

    pub fn base_select(&self) -> String {
        format!("SELECT {} FROM {}", self.select_columns_raw(), self.table)
    }

    pub fn base_insert(&self) -> String {
        format!("INSERT INTO {} ({}) ", self.table, self.columns_raw())
    }

    pub fn base_replace(&self) -> String {
        format!("REPLACE INTO {} ({}) ", self.table, self.columns_raw())
    }

    pub fn new_entity(&self) -> T {
        T::default()
    }

    /// `Get<Table>(entries, id)`: the entry with that key, else NewEntity.
    pub fn get_entity(&self, entries: &[T], id: T::Key) -> T {
        entries
            .iter()
            .find(|e| e.key() == id)
            .cloned()
            .unwrap_or_default()
    }

    // ---- SQL builders (what each method sends) ----

    pub fn find_one_sql(&self, id: T::Key) -> String {
        format!(
            "{} WHERE {} = {} LIMIT 1",
            self.base_select(),
            T::PRIMARY_KEY,
            id
        )
    }

    pub fn delete_one_sql(&self, id: T::Key) -> String {
        format!(
            "DELETE FROM {} WHERE {} = {}",
            self.table,
            T::PRIMARY_KEY,
            id
        )
    }

    /// Every column but the auto_increment one, then the key.
    pub fn update_one_stmt(&self, e: &T) -> Stmt {
        let mut set = Vec::new();
        let mut params = Vec::new();
        for (c, v) in T::COLUMNS.iter().zip(e.values()) {
            if c.auto_increment {
                continue;
            }
            set.push(if c.ty == Ty::Time {
                format!("{} = FROM_UNIXTIME(?)", c.name)
            } else {
                format!("{} = ?", c.name)
            });
            params.push(v);
        }
        params.push(e.key().into());
        Stmt {
            sql: format!(
                "UPDATE {} SET {} WHERE {} = ?",
                self.table,
                set.join(", "),
                T::PRIMARY_KEY
            ),
            params,
        }
    }

    fn values_stmt(&self, base: String, entries: &[T]) -> Stmt {
        let one: Vec<&str> = T::COLUMNS
            .iter()
            .map(|c| {
                if c.ty == Ty::Time {
                    "FROM_UNIXTIME(?)"
                } else {
                    "?"
                }
            })
            .collect();
        let one = format!("({})", one.join(","));
        Stmt {
            sql: format!("{base} VALUES {}", vec![one; entries.len()].join(",")),
            params: entries.iter().flat_map(T::values).collect(),
        }
    }

    pub fn insert_one_stmt(&self, e: &T) -> Stmt {
        self.values_stmt(self.base_insert(), std::slice::from_ref(e))
    }

    pub fn insert_many_stmt(&self, entries: &[T]) -> Stmt {
        self.values_stmt(self.base_insert(), entries)
    }

    pub fn replace_one_stmt(&self, e: &T) -> Stmt {
        self.values_stmt(self.base_replace(), std::slice::from_ref(e))
    }

    pub fn replace_many_stmt(&self, entries: &[T]) -> Stmt {
        self.values_stmt(self.base_replace(), entries)
    }

    pub fn all_sql(&self) -> String {
        self.base_select()
    }

    pub fn get_where_sql(&self, where_filter: &str) -> String {
        format!("{} WHERE {}", self.base_select(), where_filter)
    }

    pub fn delete_where_sql(&self, where_filter: &str) -> String {
        format!("DELETE FROM {} WHERE {}", self.table, where_filter)
    }

    pub fn truncate_sql(&self) -> String {
        format!("TRUNCATE TABLE {}", self.table)
    }

    pub fn max_id_sql(&self) -> String {
        format!(
            "SELECT COALESCE(MAX({}), 0) FROM {}",
            T::PRIMARY_KEY,
            self.table
        )
    }

    pub fn count_sql(&self, where_filter: &str) -> String {
        let w = if where_filter.is_empty() {
            String::new()
        } else {
            format!("WHERE {where_filter}")
        };
        format!("SELECT COUNT(*) FROM {} {}", self.table, w)
    }

    // ---- methods ----

    /// The row with that key, or NewEntity when there is none.
    pub async fn find_one(&self, db: &mut impl Queryable, id: T::Key) -> R<T> {
        let mut rows = query_rows::<T>(db, &self.find_one_sql(id)).await?;
        Ok(if rows.len() == 1 {
            rows.remove(0)
        } else {
            T::default()
        })
    }

    pub async fn delete_one(&self, db: &mut impl Queryable, id: T::Key) -> R<u64> {
        query_affected(db, &self.delete_one_sql(id)).await
    }

    pub async fn update_one(&self, db: &mut impl Queryable, e: &T) -> R<u64> {
        exec(db, self.update_one_stmt(e)).await.map(|r| r.0)
    }

    /// Returns `e` with its key set to the insert id. As in the C++, a table without an
    /// auto_increment key gets key 0 back (LastInsertedID() is 0 there).
    pub async fn insert_one(&self, db: &mut impl Queryable, mut e: T) -> R<T> {
        let (_, id) = exec(db, self.insert_one_stmt(&e)).await?;
        e.set_key(id);
        Ok(e)
    }

    pub async fn insert_many(&self, db: &mut impl Queryable, entries: &[T]) -> R<u64> {
        self.many(db, entries, false).await
    }

    pub async fn replace_one(&self, db: &mut impl Queryable, e: &T) -> R<u64> {
        exec(db, self.replace_one_stmt(e)).await.map(|r| r.0)
    }

    pub async fn replace_many(&self, db: &mut impl Queryable, entries: &[T]) -> R<u64> {
        self.many(db, entries, true).await
    }

    /// One statement per MAX_PARAMS worth of rows; pass a Transaction for all-or-nothing.
    /// An empty list sends nothing (the C++ sends `... VALUES ` and gets a syntax error, i.e. 0).
    async fn many(&self, db: &mut impl Queryable, entries: &[T], replace: bool) -> R<u64> {
        let mut n = 0;
        for chunk in entries.chunks((MAX_PARAMS / T::COLUMNS.len()).max(1)) {
            let st = if replace {
                self.replace_many_stmt(chunk)
            } else {
                self.insert_many_stmt(chunk)
            };
            n += exec(db, st).await?.0;
        }
        Ok(n)
    }

    pub async fn all(&self, db: &mut impl Queryable) -> R<Vec<T>> {
        query_rows(db, &self.all_sql()).await
    }

    /// `where_filter` is raw SQL, as in the C++ (escape values with [`crate::escape`]).
    pub async fn get_where(&self, db: &mut impl Queryable, where_filter: &str) -> R<Vec<T>> {
        query_rows(db, &self.get_where_sql(where_filter)).await
    }

    pub async fn delete_where(&self, db: &mut impl Queryable, where_filter: &str) -> R<u64> {
        query_affected(db, &self.delete_where_sql(where_filter)).await
    }

    pub async fn truncate(&self, db: &mut impl Queryable) -> R<u64> {
        query_affected(db, &self.truncate_sql()).await
    }

    pub async fn get_max_id(&self, db: &mut impl Queryable) -> R<i64> {
        query_i64(db, &self.max_id_sql()).await
    }

    pub async fn count(&self, db: &mut impl Queryable, where_filter: &str) -> R<i64> {
        query_i64(db, &self.count_sql(where_filter)).await
    }
}

/// Text-protocol query, rows decoded as `T`.
pub async fn query_rows<T: Entity>(db: &mut impl Queryable, sql: &str) -> R<Vec<T>> {
    let rows: Vec<Row> = db.query(latin1_encode(sql)).await?;
    Ok(rows.iter().map(|r| T::from_row(&Cells(r))).collect())
}

/// Text-protocol query, raw rows (for extensions that select their own columns).
pub async fn query_raw(db: &mut impl Queryable, sql: &str) -> R<Vec<Row>> {
    db.query(latin1_encode(sql)).await
}

/// Text-protocol statement; rows affected.
pub async fn query_affected(db: &mut impl Queryable, sql: &str) -> R<u64> {
    let r = db.query_iter(latin1_encode(sql)).await?;
    let n = r.affected_rows();
    r.drop_result().await?;
    Ok(n)
}

/// Text-protocol statement; (rows affected, last insert id).
pub async fn query_insert(db: &mut impl Queryable, sql: &str) -> R<(u64, u64)> {
    let r = db.query_iter(latin1_encode(sql)).await?;
    let out = (r.affected_rows(), r.last_insert_id().unwrap_or(0));
    r.drop_result().await?;
    Ok(out)
}

/// First cell of the first row through strtoll; 0 when there is none or it is NULL.
async fn query_i64(db: &mut impl Queryable, sql: &str) -> R<i64> {
    let rows = query_raw(db, sql).await?;
    Ok(rows.first().map_or(0, |r| Cells(r).i64(0, 0)))
}

/// Prepared statement with bound values; (rows affected, last insert id).
pub async fn exec(db: &mut impl Queryable, st: Stmt) -> R<(u64, u64)> {
    let r = db.exec_iter(st.sql, st.params).await?;
    let out = (r.affected_rows(), r.last_insert_id().unwrap_or(0));
    r.drop_result().await?;
    Ok(out)
}
