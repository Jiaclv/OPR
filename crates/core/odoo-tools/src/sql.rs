//! Port of `odoo/tools/sql.py` (unit: tools-d).
//!
//! The composable [`SQL`] wrapper (Python `SQL` / `LiteralSQL` with its
//! metaclass `identifier` constructor) and the schema helpers taking a cursor.
//!
//! Deviations from the Python source (details in the status file):
//! * the `to_flush` metadata (ORM fields the SQL depends on) is not carried,
//!   the ORM layer will have to extend [`SQL`] if it needs it;
//! * `SQL` named arguments (`SQL(code, **kwargs)`) go through
//!   [`crate::misc::named_to_positional_printf`], see [`SQL::format_named`];
//! * `Hash`/`Eq` are implemented directly on (code, params), replacing
//!   `misc.freehash` (unit tools-a);
//! * the Python `@deprecated` decorator becomes the Rust `#[deprecated]`
//!   attribute (`func.deprecated` is unit tools-a).

use std::fmt;
use std::hash::{Hash, Hasher};

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use odoo::exceptions::SqlErrorKind;
use odoo::prelude::*;
use odoo::sql_db::{quote_identifier, BoxFuture, Cursor};
use regex::Regex;

/// `IDENT_RE` (sql.py:27): identifiers that `SQL.identifier` accepts besides
/// Python identifiers.
static IDENT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9_][a-z0-9_$\-]*$").unwrap());

/// The `_CONFDELTYPES` mapping (sql.py:29): `ON DELETE` action → PostgreSQL
/// confdeltype code.
fn confdeltype(ondelete: &str) -> Option<&'static str> {
    match ondelete.to_uppercase().as_str() {
        "RESTRICT" => Some("r"),
        "NO ACTION" => Some("a"),
        "CASCADE" => Some("c"),
        "SET NULL" => Some("n"),
        "SET DEFAULT" => Some("d"),
        _ => None,
    }
}

/// Port of `SQL_ORDER_BY_TYPE` (sql.py:254): prescribed column order by type
/// (Python is a `defaultdict(lambda: 16, {...})`; use this function).
pub fn sql_order_by_type(column_type: &str) -> usize {
    match column_type {
        "int4" => 1,      // 4 bytes aligned on 4 bytes
        "varchar" => 2,   // variable aligned on 4 bytes
        "date" => 3,      // 4 bytes aligned on 4 bytes
        "jsonb" => 4,     // jsonb
        "text" => 5,      // variable aligned on 4 bytes
        "numeric" => 6,   // variable aligned on 4 bytes
        "bool" => 7,      // 1 byte aligned on 1 byte
        "timestamp" => 8, // 8 bytes aligned on 8 bytes
        "float8" => 9,    // 8 bytes aligned on 8 bytes
        _ => 16,          // unknown column types are put last
    }
}

// ---------------------------------------------------------------------------
// SQL
// ---------------------------------------------------------------------------

/// One argument of [`SQL::format`]: a plain parameter (Python: any value) or a
/// nested SQL term whose code is spliced in.
#[derive(Debug, Clone)]
pub enum SqlArg {
    Value(Value),
    Sql(SQL),
}

impl From<Value> for SqlArg {
    fn from(v: Value) -> SqlArg {
        SqlArg::Value(v)
    }
}
impl From<SQL> for SqlArg {
    fn from(sql: SQL) -> SqlArg {
        SqlArg::Sql(sql)
    }
}
impl From<&str> for SqlArg {
    fn from(s: &str) -> SqlArg {
        SqlArg::Value(Value::from(s))
    }
}
impl From<String> for SqlArg {
    fn from(s: String) -> SqlArg {
        SqlArg::Value(Value::from(s))
    }
}
impl From<i64> for SqlArg {
    fn from(v: i64) -> SqlArg {
        SqlArg::Value(Value::from(v))
    }
}
impl From<f64> for SqlArg {
    fn from(v: f64) -> SqlArg {
        SqlArg::Value(Value::from(v))
    }
}
impl From<bool> for SqlArg {
    fn from(v: bool) -> SqlArg {
        SqlArg::Value(Value::from(v))
    }
}

/// Port of the `SQL` class (sql.py:49): an object that wraps SQL code with its
/// parameters, designed to be composable. The code is a `%`-format string
/// supporting positional arguments (`%s`) — and named arguments
/// (`%(name)s`) through [`SQL::format_named`]. The character `%` must always
/// be escaped (as `%%`), even if the code does not have parameters, like in
/// `SQL("foo LIKE 'a%%'")`.
///
/// The arguments can be either actual parameters ([`SqlArg::Value`]), or SQL
/// objects themselves ([`SqlArg::Sql`]) which are spliced in, e.g.:
///
/// ```text
/// SQL::format(
///     "UPDATE TABLE %s SET %s",
///     [SQL::identifier(tablename)?.into(),
///      SQL::format("%s = %s", [SQL::identifier(columnname)?.into(), value])?],
/// )
/// ```
///
/// The Python metadata `to_flush` (fields the SQL depends on) is not carried;
/// see the status file.
#[derive(Debug, Clone, Default)]
pub struct SQL {
    /// The SQL code, with `%s` placeholders for the parameters.
    query: String,
    params: Vec<Value>,
}

impl SQL {
    /// `SQL(code)`: an SQL term without parameters. The code must not contain
    /// any `%s` placeholder (validated like Python's `code % ()`).
    pub fn new(code: impl Into<String>) -> OdooResult<SQL> {
        let code = code.into();
        // Python: `code % ()` — validates that the code has no `%s` and
        // collapses `%%` like Python's % operator does (SQL-unaware).
        let query = printf_format(&code, &[])?;
        Ok(SQL { query, params: Vec::new() })
    }

    /// Port of `LiteralSQL.__init__` with positional arguments (sql.py:116):
    /// `SQL(code, *args)`. Compose `code` with the arguments, which are either
    /// plain parameters ([`SqlArg::Value`]) or SQL terms ([`SqlArg::Sql`])
    /// spliced into the code, keeping the parameters in order. Python
    /// `TypeError`/`ValueError` on malformed codes become
    /// `OdooError::Internal`.
    pub fn format<I>(code: impl Into<String>, args: I) -> OdooResult<SQL>
    where
        I: IntoIterator<Item = SqlArg>,
    {
        let code = code.into();
        let mut code_list: Vec<String> = Vec::new();
        let mut params: Vec<Value> = Vec::new();
        for arg in args {
            match arg.into() {
                SqlArg::Sql(sql) => {
                    let (arg_code, arg_params) = sql.into_parts();
                    code_list.push(arg_code);
                    params.extend(arg_params);
                }
                SqlArg::Value(value) => {
                    code_list.push("%s".to_string());
                    params.push(value);
                }
            }
        }
        // code.replace('%%', '%%%%') % tuple(code_list), like the Python source:
        // the pre-escaping makes literal `%%` sequences survive this formatting
        // round in the stored query
        let escaped = code.replace("%%", "%%%%");
        let query = printf_format(&escaped, &code_list)?;
        Ok(SQL { query, params })
    }

    /// `SQL(code, **kwargs)` (sql.py:135): the named arguments are converted to
    /// positional ones by [`crate::misc::named_to_positional_printf`], then the
    /// code is formatted like in [`SQL::format`].
    pub fn format_named(code: impl Into<String>, params: &Object) -> OdooResult<SQL> {
        let (code, args) = crate::misc::named_to_positional_printf(&code.into(), params)?;
        Self::format(code, args.into_iter().map(SqlArg::Value))
    }

    /// Port of `_SQLMeta.identifier` (sql.py:40): an SQL object that represents
    /// an identifier, double-quoted. The name must be a Python identifier or
    /// match `IDENT_RE` (otherwise Python asserts).
    pub fn identifier(name: &str) -> OdooResult<SQL> {
        Self::identifier_sub_opt(name, None)
    }

    /// `SQL.identifier(name, subname)`: a qualified identifier
    /// `"name"."subname"`.
    pub fn identifier_sub(name: &str, subname: &str) -> OdooResult<SQL> {
        Self::identifier_sub_opt(name, Some(subname))
    }

    fn identifier_sub_opt(name: &str, subname: Option<&str>) -> OdooResult<SQL> {
        if !is_python_identifier(name) && !IDENT_RE.is_match(name) {
            return Err(OdooError::internal(format!("{name:?} invalid for SQL.identifier()")));
        }
        let query = match subname {
            None => format!("\"{name}\""),
            Some(subname) => {
                if !is_python_identifier(subname) && !IDENT_RE.is_match(subname) {
                    return Err(OdooError::internal(format!("{subname:?} invalid for SQL.identifier()")));
                }
                format!("\"{name}\".\"{subname}\"")
            }
        };
        Ok(SQL { query, params: Vec::new() })
    }

    /// Port of `join` (sql.py:179): join SQL objects or parameters with `self`
    /// as a separator.
    pub fn join(self, args: impl IntoIterator<Item = SqlArg>) -> OdooResult<SQL> {
        let args: Vec<SqlArg> = args.into_iter().collect();
        // optimizations for special cases
        if args.is_empty() {
            return SQL::new("");
        }
        if args.len() == 1 {
            if let SqlArg::Sql(sql) = &args[0] {
                return Ok(sql.clone());
            }
        }
        let separator = self;
        let (code, params) = separator.sql_tuple();
        if params.is_empty() {
            // code.join(("%s",) * len(args)): the separator between %s slots
            let mut format = String::new();
            for index in 0..args.len() {
                if index > 0 {
                    format.push_str(&code);
                }
                format.push_str("%s");
            }
            return SQL::format(format, args);
        }
        // general case: alternate args with self
        let format = "%s".repeat(args.len() * 2 - 1);
        let mut items: Vec<SqlArg> = Vec::with_capacity(args.len() * 2 - 1);
        for (index, arg) in args.into_iter().enumerate() {
            if index > 0 {
                items.push(SqlArg::Sql(separator.clone()));
            }
            items.push(arg);
        }
        SQL::format(format, items)
    }

    /// Port of `_sql_tuple` (sql.py:97): the tuple used to execute the query:
    /// (code, params). Python also carries `to_flush` there (dropped, see the
    /// status file).
    pub fn sql_tuple(&self) -> (String, Vec<Value>) {
        (self.query.clone(), self.params.clone())
    }

    /// Consume the SQL object into its (code, params) parts.
    pub fn into_parts(self) -> (String, Vec<Value>) {
        (self.query, self.params)
    }

    /// `bool(self)` (sql.py:108): the code is non-empty.
    pub fn is_truthy(&self) -> bool {
        !self.query.is_empty()
    }
}

/// Approximation of Python's `str.isidentifier()` (unicode identifiers).
fn is_python_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// Python's `code % tuple(items)` restricted to the printf syntax SQL codes
/// use: `%%` → `%`, `%s` → next item; anything else errors like Python
/// (`TypeError`/`ValueError` → `OdooError::Internal`).
fn printf_format(code: &str, items: &[String]) -> OdooResult<String> {
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len() + 16);
    let mut index = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '%' {
            match chars.get(i + 1).copied() {
                None => return Err(OdooError::internal(format!("incomplete format in SQL code: {code:?}"))),
                Some('%') => {
                    out.push('%');
                    i += 2;
                }
                Some('s') => match items.get(index) {
                    Some(item) => {
                        out.push_str(item);
                        index += 1;
                        i += 2;
                    }
                    None => {
                        return Err(OdooError::internal(format!(
                            "not enough arguments for format string: {code:?}"
                        )))
                    }
                },
                Some('(') => return Err(OdooError::internal(format!("format requires a mapping: {code:?}"))),
                Some(bad) => {
                    return Err(OdooError::internal(format!(
                        "unsupported format character {bad:?} in SQL code: {code:?}"
                    )))
                }
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    if index < items.len() {
        return Err(OdooError::internal(format!(
            "not all arguments converted during string formatting: {code:?}"
        )));
    }
    Ok(out)
}

impl PartialEq for SQL {
    /// `__eq__` (sql.py:100): compares code and parameters. Python compares
    /// parameters with `==` (loose numeric equality); here the comparison is
    /// the strict `Value` equality (see the status file).
    fn eq(&self, other: &Self) -> bool {
        self.query == other.query
            && self.params.len() == other.params.len()
            && self.params.iter().zip(other.params.iter()).all(|(a, b)| a == b)
    }
}
impl Eq for SQL {}

impl Hash for SQL {
    /// `__hash__` (sql.py:105): Python hashes (code, params) through
    /// `misc.freehash`; here the same data is hashed through each parameter's
    /// Python repr, keeping `Hash` consistent with `PartialEq`.
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.query.hash(state);
        for param in &self.params {
            param.py_repr().hash(state);
        }
    }
}

impl fmt::Display for SQL {
    /// `__repr__` (sql.py:175): `SQL(code, param, ...)` with Python reprs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = vec![Value::Str(self.query.clone()).py_repr()];
        parts.extend(self.params.iter().map(Value::py_repr));
        write!(f, "SQL({})", parts.join(", "))
    }
}

/// Extension trait adding `SQL` support to `odoo::sql_db::Cursor`: Python's
/// `Cursor.execute(sql)` accepts `SQL` objects directly. The futures are boxed
/// and `Send`, so that ORM methods (boxed as `Send` futures) can await them; a
/// single early-bound lifetime is what makes rustc accept sqlx's `Executor`
/// here (with `impl Future + Send` in the trait it reports "implementation of
/// `Executor` is not general enough").
pub trait CursorSqlExt {
    fn execute_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<()>>;
    /// `cr.mogrify(sql)`: render the SQL with its parameters, without running it.
    fn mogrify_sql(&self, sql: &SQL) -> OdooResult<String>;
    fn fetchone_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<Option<Vec<Value>>>>;
    fn fetchall_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<Vec<Vec<Value>>>>;
    fn dictfetchone_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<Option<Object>>>;
    fn dictfetchall_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<Vec<Object>>>;
}

impl CursorSqlExt for Cursor {
    fn execute_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<()>> {
        Box::pin(async move { self.execute(&sql.query, &sql.params).await })
    }

    fn mogrify_sql(&self, sql: &SQL) -> OdooResult<String> {
        self.mogrify(&sql.query, &sql.params)
    }

    fn fetchone_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<Option<Vec<Value>>>> {
        Box::pin(async move {
            self.execute_sql(sql).await?;
            self.fetchone().await
        })
    }

    fn fetchall_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<Vec<Vec<Value>>>> {
        Box::pin(async move {
            self.execute_sql(sql).await?;
            self.fetchall().await
        })
    }

    fn dictfetchone_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<Option<Object>>> {
        Box::pin(async move {
            self.execute_sql(sql).await?;
            self.dictfetchone().await
        })
    }

    fn dictfetchall_sql<'a>(&'a self, sql: &'a SQL) -> BoxFuture<'a, OdooResult<Vec<Object>>> {
        Box::pin(async move {
            self.execute_sql(sql).await?;
            self.dictfetchall().await
        })
    }
}

// ---------------------------------------------------------------------------
// Schema helpers (all take a cursor, like the Python module functions)
// ---------------------------------------------------------------------------

/// Port of `existing_tables` (sql.py:197): return the names of existing tables
/// among `tablenames`.
pub async fn existing_tables(cr: &Cursor, tablenames: &[&str]) -> OdooResult<Vec<String>> {
    let sql = SQL::format(
        r#"
        SELECT c.relname
          FROM pg_class c
         WHERE c.relname IN %s
           AND c.relkind IN ('r', 'v', 'm')
           AND c.relnamespace = current_schema::regnamespace
    "#,
        [SqlArg::Value(Value::Tuple(tablenames.iter().map(|name| Value::from(*name)).collect()))],
    )?;
    cr.execute_sql(&sql).await?;
    Ok(cr
        .fetchall()
        .await?
        .into_iter()
        .filter_map(|mut row| row.drain(..).next())
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect())
}

/// Port of `table_exists` (sql.py:209): return whether the given table exists.
pub async fn table_exists(cr: &Cursor, tablename: &str) -> OdooResult<bool> {
    let existing = existing_tables(cr, &[tablename]).await?;
    Ok(existing.len() == 1)
}

/// Port of `TableKind` (sql.py:214).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableKind {
    Regular,
    Temporary,
    View,
    Materialized,
    Foreign,
    Other,
}

impl TableKind {
    /// `TableKind(kind)`, where an unknown kind falls back to `Other` (the
    /// Python `except ValueError` in `table_kind`).
    fn from_relkind(kind: &str) -> TableKind {
        match kind {
            "r" => TableKind::Regular,
            "t" => TableKind::Temporary,
            "v" => TableKind::View,
            "m" => TableKind::Materialized,
            "f" => TableKind::Foreign,
            _ => TableKind::Other,
        }
    }
}

/// Port of `table_kind` (sql.py:223): return the kind of a table, if
/// `tablename` is a regular or foreign table, or a view (ignores indexes,
/// sequences, toast tables, and partitioned tables; unlogged tables are
/// considered regular). Returns `None` when the relation does not exist.
pub async fn table_kind(cr: &Cursor, tablename: &str) -> OdooResult<Option<TableKind>> {
    let sql = SQL::format(
        r#"
        SELECT c.relkind, c.relpersistence
          FROM pg_class c
         WHERE c.relname = %s
           AND c.relnamespace = current_schema::regnamespace
    "#,
        [SqlArg::Value(Value::from(tablename))],
    )?;
    cr.execute_sql(&sql).await?;
    if cr.rowcount().await == 0 {
        return Ok(None);
    }

    let row = cr.fetchone().await?.unwrap_or_default();
    let kind = row.first().and_then(Value::as_str).unwrap_or_default();
    let persistence = row.get(1).and_then(Value::as_str).unwrap_or_default();
    // special case: permanent, temporary, and unlogged tables differ by their
    // relpersistence, they're all "ordinary" (relkind = r)
    if kind == "r" {
        return Ok(Some(if persistence == "t" { TableKind::Temporary } else { TableKind::Regular }));
    }
    Ok(Some(TableKind::from_relkind(kind)))
}

/// Port of `create_model_table` (sql.py:267): create the table for a model.
/// `columns` are `(colname, coldef, colcomment)` triples.
pub async fn create_model_table(
    cr: &Cursor,
    tablename: &str,
    comment: Option<&str>,
    columns: &[(&str, SQL, Option<&str>)],
) -> OdooResult<()> {
    let mut colspecs = vec![SQL::new("id SERIAL NOT NULL")?];
    for (colname, coldef, _) in columns {
        colspecs.push(SQL::format(
            "%s %s",
            [SQL::identifier(colname)?.into(), coldef.clone().into()],
        )?);
    }
    colspecs.push(SQL::new("PRIMARY KEY(id)")?);
    let mut queries = vec![SQL::format(
        "CREATE TABLE %s (%s)",
        [
            SQL::identifier(tablename)?.into(),
            SQL::new(", ")?.join(colspecs.into_iter().map(SqlArg::Sql))?.into(),
        ],
    )?];
    if let Some(comment) = comment {
        queries.push(SQL::format(
            "COMMENT ON TABLE %s IS %s",
            [SQL::identifier(tablename)?.into(), SqlArg::Value(Value::from(comment))],
        )?);
    }
    for (colname, _, colcomment) in columns {
        queries.push(SQL::format(
            "COMMENT ON COLUMN %s IS %s",
            [
                SQL::identifier_sub(tablename, colname)?.into(),
                SqlArg::Value(colcomment.map(Value::from).unwrap_or(Value::Null)),
            ],
        )?);
    }
    cr.execute_sql(&SQL::new("; ")?.join(queries.into_iter().map(SqlArg::Sql))?).await?;

    log::debug!("Table {tablename:?}: created");
    Ok(())
}

/// Port of `table_columns` (sql.py:292): return a dict mapping column names to
/// their configuration (the row data from `information_schema.columns`).
pub async fn table_columns(cr: &Cursor, tablename: &str) -> OdooResult<IndexMap<String, Object>> {
    // Do not select the field `character_octet_length` from
    // `information_schema.columns` because specific access right restriction in
    // the context of shared hosting (Heroku, OVH, ...) might prevent a postgres
    // user to read this field.
    let sql = SQL::format(
        r#"
        SELECT a.attname AS column_name,
               coalesce(bt.typname, t.typname) AS udt_name,
               information_schema._pg_char_max_length(information_schema._pg_truetypid(a.*, t.*), information_schema._pg_truetypmod(a.*, t.*)) AS character_maximum_length,
               CASE WHEN a.attnotnull OR t.typtype = 'd' AND t.typnotnull THEN 'NO'
                    ELSE 'YES'
               END AS is_nullable
          FROM pg_attribute a
          JOIN pg_class c
            ON a.attrelid = c.oid
          JOIN pg_namespace nc
            ON c.relnamespace = nc.oid
          JOIN pg_type t
            ON a.atttypid = t.oid
     LEFT JOIN (pg_type bt JOIN pg_namespace nbt ON bt.typnamespace = nbt.oid)
            ON t.typtype = 'd'::"char"
           AND t.typbasetype = bt.oid
         WHERE nc.nspname = current_schema
           AND a.attnum > 0
           AND NOT a.attisdropped
           AND c.relkind IN ('r', 'v', 'f', 'p')
           AND (pg_has_role(c.relowner, 'USAGE'::text) OR has_column_privilege(c.oid, a.attnum, 'SELECT, INSERT, UPDATE, REFERENCES'))
           AND c.relname=%s
    "#,
        [SqlArg::Value(Value::from(tablename))],
    )?;
    cr.execute_sql(&sql).await?;
    Ok(cr
        .dictfetchall()
        .await?
        .into_iter()
        .map(|row| {
            let name = row.get("column_name").and_then(Value::as_str).unwrap_or_default().to_string();
            (name, row)
        })
        .collect())
}

/// Port of `column_exists` (sql.py:327): return whether the given column
/// exists.
pub async fn column_exists(cr: &Cursor, tablename: &str, columnname: &str) -> OdooResult<bool> {
    let sql = SQL::format(
        r#"
        SELECT 1
          FROM pg_attribute a
          JOIN pg_class c
            ON a.attrelid = c.oid
          JOIN pg_namespace nc
            ON c.relnamespace = nc.oid
         WHERE nc.nspname = current_schema
           AND a.attnum > 0
           AND NOT a.attisdropped
           AND c.relkind IN ('r', 'v', 'f', 'p')
           AND (pg_has_role(c.relowner, 'USAGE'::text) OR has_column_privilege(c.oid, a.attnum, 'SELECT, INSERT, UPDATE, REFERENCES'))
           AND c.relname=%s
           AND a.attname=%s
    "#,
        [SqlArg::Value(Value::from(tablename)), SqlArg::Value(Value::from(columnname))],
    )?;
    cr.execute_sql(&sql).await?;
    Ok(cr.rowcount().await != 0)
}

/// A column type: Python `str | SQL`. A plain type name is quoted as an
/// identifier, an SQL term is spliced as is.
#[derive(Debug, Clone)]
pub enum StrOrSql {
    Str(String),
    Sql(SQL),
}

impl From<&str> for StrOrSql {
    fn from(s: &str) -> StrOrSql {
        StrOrSql::Str(s.to_string())
    }
}
impl From<String> for StrOrSql {
    fn from(s: String) -> StrOrSql {
        StrOrSql::Str(s)
    }
}
impl From<SQL> for StrOrSql {
    fn from(sql: SQL) -> StrOrSql {
        StrOrSql::Sql(sql)
    }
}

impl fmt::Display for StrOrSql {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StrOrSql::Str(s) => f.write_str(s),
            StrOrSql::Sql(sql) => f.write_str(&sql.query),
        }
    }
}

/// Port of `create_column` (sql.py:348): create a column with the given type.
pub async fn create_column(
    cr: &Cursor,
    tablename: &str,
    columnname: &str,
    columntype: StrOrSql,
    comment: Option<&str>,
) -> OdooResult<()> {
    let columntype_sql = match &columntype {
        StrOrSql::Str(name) => SQL::identifier(name)?,
        StrOrSql::Sql(sql) => sql.clone(),
    };
    let mut sql = SQL::format(
        "ALTER TABLE %s ADD COLUMN %s %s",
        [
            SQL::identifier(tablename)?.into(),
            SQL::identifier(columnname)?.into(),
            columntype_sql.into(),
        ],
    )?;
    if let Some(comment) = comment {
        sql = SQL::format(
            "%s; %s",
            [
                sql.into(),
                SQL::format(
                    "COMMENT ON COLUMN %s IS %s",
                    [
                        SQL::identifier_sub(tablename, columnname)?.into(),
                        SqlArg::Value(Value::from(comment)),
                    ],
                )?
                .into(),
            ],
        )?;
    }
    cr.execute_sql(&sql).await?;
    log::debug!("Table {tablename:?}: added column {columnname:?} of type {columntype}");
    Ok(())
}

/// Port of `rename_column` (sql.py:365): rename the given column.
pub async fn rename_column(cr: &Cursor, tablename: &str, columnname1: &str, columnname2: &str) -> OdooResult<()> {
    let sql = SQL::format(
        "ALTER TABLE %s RENAME COLUMN %s TO %s",
        [
            SQL::identifier(tablename)?.into(),
            SQL::identifier(columnname1)?.into(),
            SQL::identifier(columnname2)?.into(),
        ],
    )?;
    cr.execute_sql(&sql).await?;
    log::debug!("Table {tablename:?}: renamed column {columnname1:?} to {columnname2:?}");
    Ok(())
}

/// Port of `convert_column` (sql.py:376): convert the column to the given
/// type.
pub async fn convert_column(cr: &Cursor, tablename: &str, columnname: &str, columntype: StrOrSql) -> OdooResult<()> {
    let columntype_sql = match columntype {
        StrOrSql::Str(name) => SQL::identifier(&name)?,
        StrOrSql::Sql(sql) => sql,
    };
    let using = SQL::format("%s::%s", [SQL::identifier(columnname)?.into(), columntype_sql.clone().into()])?;
    _convert_column(cr, tablename, columnname, columntype_sql, using).await
}

/// Port of `convert_column_translatable` (sql.py:384): convert the column
/// from/to a 'jsonb' translated field column.
pub async fn convert_column_translatable(
    cr: &Cursor,
    tablename: &str,
    columnname: &str,
    columntype: StrOrSql,
) -> OdooResult<()> {
    drop_index(cr, &make_index_name(tablename, columnname), tablename).await?;
    let is_jsonb = match &columntype {
        StrOrSql::Str(name) => name == "jsonb",
        StrOrSql::Sql(sql) => sql.query == "jsonb" && sql.params.is_empty(),
    };
    let using = if is_jsonb {
        SQL::format(
            "CASE WHEN %s IS NOT NULL THEN jsonb_build_object('en_US', %s::varchar) END",
            [SQL::identifier(columnname)?.into(), SQL::identifier(columnname)?.into()],
        )?
    } else {
        SQL::format("%s->>'en_US'", [SQL::identifier(columnname)?.into()])?
    };
    let columntype_sql = match columntype {
        StrOrSql::Str(name) => SQL::identifier(&name)?,
        StrOrSql::Sql(sql) => sql,
    };
    _convert_column(cr, tablename, columnname, columntype_sql, using).await
}

/// Port of `_convert_column` (sql.py:397).
async fn _convert_column(
    cr: &Cursor,
    tablename: &str,
    columnname: &str,
    columntype: SQL,
    using: SQL,
) -> OdooResult<()> {
    let query = SQL::format(
        "ALTER TABLE %s ALTER COLUMN %s DROP DEFAULT, ALTER COLUMN %s TYPE %s USING %s",
        [
            SQL::identifier(tablename)?.into(),
            SQL::identifier(columnname)?.into(),
            SQL::identifier(columnname)?.into(),
            columntype.clone().into(),
            using.into(),
        ],
    )?;
    // with cr.savepoint(flush=False): cr.execute(query) — on a
    // psycopg2.NotSupportedError (SQLSTATE 0A000), drop the depending views
    // and retry.
    let attempt: Option<OdooError> = {
        let mut savepoint = cr.savepoint(false).await?;
        match cr.execute_sql(&query).await {
            Ok(()) => {
                savepoint.release().await?;
                None
            }
            Err(err) => {
                savepoint.rollback().await?;
                Some(err)
            }
        }
    };
    match attempt {
        None => {}
        Some(err) if is_not_supported_error(&err) => {
            drop_depending_views(cr, tablename, columnname).await?;
            cr.execute_sql(&query).await?;
        }
        Some(err) => return Err(err),
    }
    log::debug!("Table {tablename:?}: column {columnname:?} changed to type {columntype}");
    Ok(())
}

/// `psycopg2.NotSupportedError` (SQLSTATE class 0A).
fn is_not_supported_error(err: &OdooError) -> bool {
    matches!(err, OdooError::Sql(sql_err) if sql_err.kind == SqlErrorKind::FeatureNotSupported)
}

/// Port of `drop_depending_views` (sql.py:414): drop views depending on a
/// field to allow the ORM to resize it in-place.
pub async fn drop_depending_views(cr: &Cursor, table: &str, column: &str) -> OdooResult<()> {
    for (view, kind) in get_depending_views(cr, table, column).await? {
        let kind_sql = if kind == "m" { SQL::new("MATERIALIZED VIEW")? } else { SQL::new("VIEW")? };
        cr.execute_sql(&SQL::format(
            "DROP %s IF EXISTS %s CASCADE",
            [kind_sql.into(), SQL::identifier(&view)?.into()],
        )?)
        .await?;
        log::debug!("Drop view {view:?}");
    }
    Ok(())
}

/// Port of `get_depending_views` (sql.py:425), returns `(view, kind)` pairs.
pub async fn get_depending_views(cr: &Cursor, table: &str, column: &str) -> OdooResult<Vec<(String, String)>> {
    // http://stackoverflow.com/a/11773226/75349
    let sql = SQL::format(
        r#"
        SELECT distinct quote_ident(dependee.relname), dependee.relkind
        FROM pg_depend
        JOIN pg_rewrite ON pg_depend.objid = pg_rewrite.oid
        JOIN pg_class as dependee ON pg_rewrite.ev_class = dependee.oid
        JOIN pg_class as dependent ON pg_depend.refobjid = dependent.oid
        JOIN pg_attribute ON pg_depend.refobjid = pg_attribute.attrelid
            AND pg_depend.refobjsubid = pg_attribute.attnum
        WHERE dependent.relname = %s
        AND dependent.relnamespace = current_schema::regnamespace
        AND pg_attribute.attnum > 0
        AND pg_attribute.attname = %s
        AND dependee.relkind in ('v', 'm')
    "#,
        [SqlArg::Value(Value::from(table)), SqlArg::Value(Value::from(column))],
    )?;
    cr.execute_sql(&sql).await?;
    Ok(cr
        .fetchall()
        .await?
        .into_iter()
        .filter_map(|mut row| {
            if row.len() < 2 {
                return None;
            }
            let kind = row.pop().and_then(|v| v.as_str().map(str::to_string))?;
            let name = row.pop().and_then(|v| v.as_str().map(str::to_string))?;
            Some((name, kind))
        })
        .collect())
}

/// Port of `set_not_null` (sql.py:444): add a NOT NULL constraint on the given
/// column.
pub async fn set_not_null(cr: &Cursor, tablename: &str, columnname: &str) -> OdooResult<()> {
    let query = SQL::format(
        "ALTER TABLE %s ALTER COLUMN %s SET NOT NULL",
        [SQL::identifier(tablename)?.into(), SQL::identifier(columnname)?.into()],
    )?;
    cr.execute_sql(&query).await?;
    log::debug!("Table {tablename:?}: column {columnname:?}: added constraint NOT NULL");
    Ok(())
}

/// Port of `drop_not_null` (sql.py:454): drop the NOT NULL constraint on the
/// given column. (The Python source annotates `cr: str` by mistake; the
/// parameter order is kept as is.)
pub async fn drop_not_null(cr: &Cursor, tablename: &str, columnname: &str) -> OdooResult<()> {
    let sql = SQL::format(
        "ALTER TABLE %s ALTER COLUMN %s DROP NOT NULL",
        [SQL::identifier(tablename)?.into(), SQL::identifier(columnname)?.into()],
    )?;
    cr.execute_sql(&sql).await?;
    log::debug!("Table {tablename:?}: column {columnname:?}: dropped constraint NOT NULL");
    Ok(())
}

/// Port of `constraint_definition` (sql.py:463): return the given constraint's
/// definition, or `None` when it does not exist.
pub async fn constraint_definition(cr: &Cursor, tablename: &str, constraintname: &str) -> OdooResult<Option<String>> {
    let sql = SQL::format(
        r#"
        SELECT COALESCE(d.description, pg_get_constraintdef(c.oid))
        FROM pg_constraint c
        JOIN pg_class t ON t.oid = c.conrelid
        LEFT JOIN pg_description d ON c.oid = d.objoid
        WHERE t.relname = %s AND conname = %s
        AND t.relnamespace = current_schema::regnamespace
    "#,
        [SqlArg::Value(Value::from(tablename)), SqlArg::Value(Value::from(constraintname))],
    )?;
    cr.execute_sql(&sql).await?;
    if cr.rowcount().await == 0 {
        return Ok(None);
    }
    Ok(cr
        .fetchone()
        .await?
        .and_then(|mut row| row.drain(..).next())
        .and_then(|value| value.as_str().map(str::to_string)))
}

/// Port of `add_constraint` (sql.py:476): add a constraint on the given table.
pub async fn add_constraint(cr: &Cursor, tablename: &str, constraintname: &str, definition: &str) -> OdooResult<()> {
    let query1 = SQL::format(
        "ALTER TABLE %s ADD CONSTRAINT %s %s",
        [
            SQL::identifier(tablename)?.into(),
            SQL::identifier(constraintname)?.into(),
            SQL::new(definition.replace('%', "%%"))?.into(),
        ],
    )?;
    let query2 = SQL::format(
        "COMMENT ON CONSTRAINT %s ON %s IS %s",
        [
            SQL::identifier(constraintname)?.into(),
            SQL::identifier(tablename)?.into(),
            SqlArg::Value(Value::from(definition)),
        ],
    )?;
    cr.execute_sql(&query1).await?;
    cr.execute_sql(&query2).await?;
    log::debug!("Table {tablename:?}: added constraint {constraintname:?} as {definition}");
    Ok(())
}

/// Port of `drop_constraint` (sql.py:491): drop the given constraint.
pub async fn drop_constraint(cr: &Cursor, tablename: &str, constraintname: &str) -> OdooResult<()> {
    let sql = SQL::format(
        "ALTER TABLE %s DROP CONSTRAINT %s",
        [SQL::identifier(tablename)?.into(), SQL::identifier(constraintname)?.into()],
    )?;
    cr.execute_sql(&sql).await?;
    log::debug!("Table {tablename:?}: dropped constraint {constraintname:?}");
    Ok(())
}

/// Port of `add_foreign_key` (sql.py:500): create the given foreign key.
pub async fn add_foreign_key(
    cr: &Cursor,
    tablename1: &str,
    columnname1: &str,
    tablename2: &str,
    columnname2: &str,
    ondelete: &str,
) -> OdooResult<()> {
    let sql = SQL::format(
        "ALTER TABLE %s ADD FOREIGN KEY (%s) REFERENCES %s(%s) ON DELETE %s",
        [
            SQL::identifier(tablename1)?.into(),
            SQL::identifier(columnname1)?.into(),
            SQL::identifier(tablename2)?.into(),
            SQL::identifier(columnname2)?.into(),
            SQL::new(ondelete)?.into(),
        ],
    )?;
    cr.execute_sql(&sql).await?;
    log::debug!(
        "Table {tablename1:?}: added foreign key {columnname1:?} references {tablename2:?}({columnname2:?}) ON DELETE {ondelete}"
    );
    Ok(())
}

/// Port of `get_foreign_keys` (sql.py:512): the names of the foreign keys
/// matching the given tables/columns and `ON DELETE` action. An unknown
/// `ondelete` raises like the Python `KeyError`.
pub async fn get_foreign_keys(
    cr: &Cursor,
    tablename1: &str,
    columnname1: &str,
    tablename2: &str,
    columnname2: &str,
    ondelete: &str,
) -> OdooResult<Vec<String>> {
    let deltype = confdeltype(ondelete).ok_or_else(|| OdooError::internal(format!("{ondelete:?}")))?;
    let sql = SQL::format(
        r#"
            SELECT fk.conname as name
            FROM pg_constraint AS fk
            JOIN pg_class AS c1 ON fk.conrelid = c1.oid
            JOIN pg_class AS c2 ON fk.confrelid = c2.oid
            JOIN pg_attribute AS a1 ON a1.attrelid = c1.oid AND fk.conkey[1] = a1.attnum
            JOIN pg_attribute AS a2 ON a2.attrelid = c2.oid AND fk.confkey[1] = a2.attnum
            WHERE fk.contype = 'f'
            AND c1.relname = %s
            AND a1.attname = %s
            AND c2.relname = %s
            AND a2.attname = %s
            AND c1.relnamespace = current_schema::regnamespace
            AND fk.confdeltype = %s
        "#,
        [
            SqlArg::Value(Value::from(tablename1)),
            SqlArg::Value(Value::from(columnname1)),
            SqlArg::Value(Value::from(tablename2)),
            SqlArg::Value(Value::from(columnname2)),
            SqlArg::Value(Value::from(deltype)),
        ],
    )?;
    cr.execute_sql(&sql).await?;
    Ok(cr
        .fetchall()
        .await?
        .into_iter()
        .filter_map(|mut row| row.drain(..).next())
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect())
}

/// Port of `fix_foreign_key` (sql.py:536): update the foreign keys between
/// tables to match the given one, and return `true` if the given foreign key
/// has been recreated. Deprecated in the Python source ("Removed after 20.0").
#[deprecated(note = "Removed after 20.0 (sql.py:535)")]
pub async fn fix_foreign_key(
    cr: &Cursor,
    tablename1: &str,
    columnname1: &str,
    tablename2: &str,
    columnname2: &str,
    ondelete: &str,
) -> OdooResult<bool> {
    // Do not use 'information_schema' here, as those views are awfully slow!
    let deltype = confdeltype(&ondelete.to_uppercase()).unwrap_or("a");
    let sql = SQL::format(
        r#" SELECT con.conname, c2.relname, a2.attname, con.confdeltype as deltype
              FROM pg_constraint as con, pg_class as c1, pg_class as c2,
                   pg_attribute as a1, pg_attribute as a2
             WHERE con.contype='f' AND con.conrelid=c1.oid AND con.confrelid=c2.oid
               AND array_lower(con.conkey, 1)=1 AND con.conkey[1]=a1.attnum
               AND array_lower(con.confkey, 1)=1 AND con.confkey[1]=a2.attnum
               AND a1.attrelid=c1.oid AND a2.attrelid=c2.oid
               AND c1.relname=%s AND a1.attname=%s
               AND c1.relnamespace = current_schema::regnamespace "#,
        [SqlArg::Value(Value::from(tablename1)), SqlArg::Value(Value::from(columnname1))],
    )?;
    cr.execute_sql(&sql).await?;
    let mut found = false;
    for fk in cr.fetchall().await? {
        let matches = fk.len() == 4
            && fk[1].as_str().is_some_and(|s| s == tablename2)
            && fk[2].as_str().is_some_and(|s| s == columnname2)
            && fk[3].as_str().is_some_and(|s| s == deltype);
        if !found && matches {
            found = true;
        } else {
            let constraintname = fk.first().and_then(Value::as_str).unwrap_or_default().to_string();
            drop_constraint(cr, tablename1, &constraintname).await?;
        }
    }
    if found {
        return Ok(false);
    }
    add_foreign_key(cr, tablename1, columnname1, tablename2, columnname2, ondelete).await?;
    Ok(true)
}

/// Port of `index_exists` (sql.py:566): return whether the given index exists.
pub async fn index_exists(cr: &Cursor, indexname: &str) -> OdooResult<bool> {
    let sql = SQL::format(
        "SELECT 1 FROM pg_indexes WHERE indexname=%s AND schemaname = current_schema",
        [SqlArg::Value(Value::from(indexname))],
    )?;
    cr.execute_sql(&sql).await?;
    Ok(cr.rowcount().await != 0)
}

/// Port of `check_index_exist` (sql.py:574). Deprecated in the Python source.
#[deprecated(note = "Removed after 20.0 (sql.py:573)")]
pub async fn check_index_exist(cr: &Cursor, indexname: &str) -> OdooResult<()> {
    if !index_exists(cr, indexname).await? {
        return Err(OdooError::internal(format!("{indexname} does not exist")));
    }
    Ok(())
}

/// Port of `index_definition` (sql.py:578): read the index definition and
/// comment from the database, or `(None, None)` when the index does not exist.
pub async fn index_definition(cr: &Cursor, indexname: &str) -> OdooResult<(Option<String>, Option<String>)> {
    let sql = SQL::format(
        r#"
        SELECT idx.indexdef, d.description
        FROM pg_class c
        JOIN pg_indexes idx ON c.relname = idx.indexname
        LEFT JOIN pg_description d ON c.oid = d.objoid
        WHERE c.relname = %s AND c.relkind = 'i'
          AND c.relnamespace = current_schema::regnamespace
    "#,
        [SqlArg::Value(Value::from(indexname))],
    )?;
    cr.execute_sql(&sql).await?;
    if cr.rowcount().await == 0 {
        return Ok((None, None));
    }
    let row = cr.fetchone().await?.unwrap_or_default();
    let mut values = row.into_iter();
    let text = |value: Option<Value>| value.and_then(|v| v.as_str().map(str::to_string));
    Ok((text(values.next()), text(values.next())))
}

/// Port of `create_index` (sql.py:591): create the given index unless it
/// exists.
///
/// * `method`: the type of the index (default: btree)
/// * `where_clause`: WHERE clause for the index (default: '')
/// * `comment`: the comment to set on the index
/// * `unique`: whether the index is unique or not (default: false)
pub async fn create_index(
    cr: &Cursor,
    indexname: &str,
    tablename: &str,
    expressions: &[&str],
    method: &str,
    where_clause: &str,
    comment: Option<&str>,
    unique: bool,
) -> OdooResult<()> {
    if expressions.is_empty() {
        return Err(OdooError::internal("Missing expressions"));
    }
    if index_exists(cr, indexname).await? {
        return Ok(());
    }
    let mut expression_sqls = Vec::with_capacity(expressions.len());
    for expression in expressions {
        expression_sqls.push(SQL::new(*expression)?);
    }
    let where_sql = if where_clause.is_empty() {
        SQL::new("")?
    } else {
        SQL::format(" WHERE %s", [SQL::new(where_clause)?.into()])?
    };
    let definition = SQL::format(
        "USING %s (%s)%s",
        [
            SQL::identifier(&method.to_lowercase())?.into(),
            SQL::new(", ")?.join(expression_sqls.into_iter().map(SqlArg::Sql))?.into(),
            where_sql.into(),
        ],
    )?;
    add_index(cr, indexname, tablename, StrOrSql::Sql(definition), unique, comment).await
}

/// Port of `add_index` (sql.py:624): create an index. A string definition is
/// protected against `%`-formatting like the Python source does
/// (`definition.replace('%', '%%')`).
pub async fn add_index(
    cr: &Cursor,
    indexname: &str,
    tablename: &str,
    definition: StrOrSql,
    unique: bool,
    comment: Option<&str>,
) -> OdooResult<()> {
    let definition_sql = match definition {
        StrOrSql::Str(definition) => SQL::new(definition.replace('%', "%%"))?,
        StrOrSql::Sql(sql) => sql,
    };
    let query = SQL::format(
        "CREATE %sINDEX %s ON %s %s",
        [
            if unique { SQL::new("UNIQUE ")? } else { SQL::new("")? }.into(),
            SQL::identifier(indexname)?.into(),
            SQL::identifier(tablename)?.into(),
            definition_sql.into(),
        ],
    )?;
    let query_comment = match comment {
        Some(comment) => Some(SQL::format(
            "COMMENT ON INDEX %s IS %s",
            [SQL::identifier(indexname)?.into(), SqlArg::Value(Value::from(comment))],
        )?),
        None => None,
    };
    cr.execute_sql(&query).await?;
    if let Some(query_comment) = &query_comment {
        cr.execute_sql(query_comment).await?;
    }
    log::debug!("Table {tablename:?}: created index {indexname:?}");
    Ok(())
}

/// Port of `drop_index` (sql.py:645): drop the given index if it exists.
pub async fn drop_index(cr: &Cursor, indexname: &str, tablename: &str) -> OdooResult<()> {
    let sql = SQL::format("DROP INDEX IF EXISTS %s", [SQL::identifier(indexname)?.into()])?;
    cr.execute_sql(&sql).await?;
    log::debug!("Table {tablename:?}: dropped index {indexname:?}");
    Ok(())
}

/// Port of `drop_view_if_exists` (sql.py:651).
pub async fn drop_view_if_exists(cr: &Cursor, viewname: &str) -> OdooResult<()> {
    match table_kind(cr, viewname).await? {
        Some(TableKind::View) => {
            cr.execute_sql(&SQL::format("DROP VIEW %s CASCADE", [SQL::identifier(viewname)?.into()])?).await?;
        }
        Some(TableKind::Materialized) => {
            cr.execute_sql(&SQL::format(
                "DROP MATERIALIZED VIEW %s CASCADE",
                [SQL::identifier(viewname)?.into()],
            )?)
            .await?;
        }
        _ => {}
    }
    Ok(())
}

/// Port of `escape_psql` (sql.py:660). Deprecated since 20.0 in favor of
/// [`escape_like_value`].
#[deprecated(note = "Since 20.0, use escape_like_value (sql.py:659)")]
pub fn escape_psql(to_escape: &str) -> String {
    escape_like_value(to_escape)
}

/// Port of `escape_like_value` (sql.py:664): escapes a string for injection
/// into a LIKE statement.
pub fn escape_like_value(to_escape: &str) -> String {
    to_escape.replace('\\', r"\\").replace('%', r"\%").replace('_', r"\_")
}

/// Port of `reverse_order` (sql.py:670): reverse an ORDER BY clause.
/// Deprecated in the Python source ("Removed after 20.0").
#[deprecated(note = "Removed after 20.0 (sql.py:669)")]
pub fn reverse_order(order: &str) -> String {
    let mut items = Vec::new();
    for item in order.split(',') {
        let lowered = item.to_lowercase();
        let item: Vec<&str> = lowered.split_whitespace().collect();
        // an empty item would raise IndexError in the Python source; here an
        // empty column name is passed through instead
        let column = item.first().copied().unwrap_or("");
        let direction = if item.get(1..).unwrap_or(&[]) == ["desc"] { "asc" } else { "desc" };
        items.push(format!("{column} {direction}"));
    }
    items.join(", ")
}

/// Port of `increment_fields_skiplock` (sql.py:680): increment 'friendly' the
/// given `fields` of the records. If a record is locked, the update is skipped.
/// It doesn't invalidate the cache since the update is not critical. Returns
/// whether the specified fields were incremented on any record.
///
/// Adapted signature: the Python function takes a recordset and asserts
/// `records._fields[field].type == 'integer'` and calls
/// `records.invalidate_recordset(fields)` before running the query — both are
/// ORM concerns the caller must handle; the recordset is reduced here to its
/// table name and ids, which is all the query needs.
pub async fn increment_fields_skiplock(
    cr: &Cursor,
    tablename: &str,
    ids: &[i64],
    fields: &[&str],
) -> OdooResult<bool> {
    if ids.is_empty() {
        return Ok(false);
    }
    let mut field_sqls = Vec::with_capacity(fields.len());
    for field in fields {
        field_sqls.push(SQL::format(
            "%s = COALESCE(%s, 0) + 1",
            [SQL::identifier(field)?.into(), SQL::identifier(field)?.into()],
        )?);
    }
    let sql = SQL::format(
        "
        UPDATE %s
           SET %s
         WHERE id IN (SELECT id FROM %s WHERE id = ANY(%s) FOR UPDATE SKIP LOCKED)
        ",
        [
            SQL::identifier(tablename)?.into(),
            SQL::new(", ")?.join(field_sqls.into_iter().map(SqlArg::Sql))?.into(),
            SQL::identifier(tablename)?.into(),
            SqlArg::Value(Value::Array(ids.iter().map(|id| Value::from(*id)).collect())),
        ],
    )?;
    cr.execute_sql(&sql).await?;
    Ok(cr.rowcount().await != 0)
}

/// Port of `value_to_translated_trigram_pattern` (sql.py:717): escape a value
/// to match a translated field's trigram index content. The trigram index
/// function `jsonb_path_query_array("column_name", '$.*')::text` uses all
/// translations' representations to build the indexed text, so the original
/// text needs to be JSON-escaped correctly to match it.
pub fn value_to_translated_trigram_pattern(value: &str) -> String {
    if value.chars().count() < 3 {
        // matching less than 3 characters will not take advantage of the index
        return "%".to_string();
    }

    // apply JSON escaping to value (without the surrounding quotes); like
    // json.dumps(value, ensure_ascii=False), non-ascii characters are kept
    let json_escaped = json_string_inner(value);

    // apply PG wildcard escaping to JSON-escaped text
    static WILDCARD_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(_|%|\\)").unwrap());
    let wildcard_escaped = WILDCARD_RE.replace_all(&json_escaped, "\\$1").into_owned();

    // add wildcards around it to get the pattern
    format!("%{wildcard_escaped}%")
}

/// Port of `pattern_to_translated_trigram_pattern` (sql.py:743): escape a
/// pattern to match a translated field's trigram index content.
pub fn pattern_to_translated_trigram_pattern(pattern: &str) -> String {
    // find the parts around (non-escaped) wildcard characters (_, %): Python
    // uses a lookbehind-based regex, the sweep below is equivalent (an escaped
    // character is `\` + one char, so a wildcard preceded by an odd number of
    // backslashes stays escaped)
    let mut sub_patterns: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            current.push('\\');
            if let Some(escaped) = chars.next() {
                current.push(escaped);
            }
        } else if c == '_' || c == '%' {
            sub_patterns.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    // the tail up to the end of the string (the `$` of the Python regex)
    sub_patterns.push(current);

    // unescape PG wildcards from each sub pattern (\% becomes %), like
    // re.sub(r'\\(.|$)', r'\1', t, flags=re.DOTALL)
    let sub_texts: Vec<String> = sub_patterns
        .iter()
        .map(|t| {
            let mut out = String::with_capacity(t.len());
            let mut it = t.chars();
            while let Some(c) = it.next() {
                if c == '\\' {
                    if let Some(escaped) = it.next() {
                        out.push(escaped);
                    }
                } else {
                    out.push(c);
                }
            }
            out
        })
        .collect();

    // apply JSON escaping to sub texts having at least 3 characters
    let json_escaped: Vec<String> = sub_texts.iter().filter(|t| t.chars().count() >= 3).map(|t| json_string_inner(t)).collect();

    // apply PG wildcard escaping to JSON-escaped texts (% becomes \%)
    static WILDCARD_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(_|%|\\)").unwrap());
    let wildcard_escaped: Vec<String> = json_escaped
        .iter()
        .map(|t| WILDCARD_RE.replace_all(t, "\\$1").into_owned())
        .collect();

    // replace the original wildcard characters by %
    if wildcard_escaped.is_empty() {
        "%".to_string()
    } else {
        format!("%{}%", wildcard_escaped.join("%"))
    }
}

/// `json.dumps(value, ensure_ascii=False)[1:-1]` — the JSON-escaped string
/// without its surrounding quotes (serde_json escapes the same characters).
fn json_string_inner(value: &str) -> String {
    let dumped = serde_json::to_string(value).unwrap_or_default();
    dumped[1..dumped.len().saturating_sub(1)].to_string()
}

/// Port of `make_identifier` (sql.py:776): return `identifier`, possibly
/// modified to fit PostgreSQL's identifier size limitation (63). If too long,
/// `identifier` is truncated and padded with a hash to make it mostly unique.
pub fn make_identifier(identifier: &str) -> String {
    // if length exceeds the PostgreSQL limit of 63 characters.
    if identifier.chars().count() > 63 {
        // We have to fit a crc32 hash and one underscore into a 63 character
        // alias. The remaining space we can use to add a human readable prefix.
        let crc = crc32(identifier.as_bytes());
        format!("{}_{crc:08x}", identifier.chars().take(54).collect::<String>())
    } else {
        identifier.to_string()
    }
}

/// `binascii.crc32` / `zlib.crc32`: the IEEE 802.3 CRC-32 (not in the crate
/// dependencies, implemented per the standard algorithm).
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Port of `make_index_name` (sql.py:788): return an index name according to
/// conventions for the given table and column.
pub fn make_index_name(table_name: &str, column_name: &str) -> String {
    make_identifier(&format!("{table_name}__{column_name}_index"))
}

/// Port of `quoted_identifier` (sql.py:793): quote a database identifier.
/// Use instead of [`SQL::identifier`] to accept all kinds of identifiers.
///
/// Python calls `psycopg2.extensions.quote_ident(name, cr._cnx)` on the server
/// connection; the quoting is done client-side here with
/// `odoo::sql_db::quote_identifier` (double quotes, inner quotes doubled), the
/// `cr` parameter is kept for signature fidelity.
pub fn quoted_identifier(_cr: &Cursor, name: &str) -> SQL {
    SQL { query: quote_identifier(name), params: Vec::new() }
}

/// The token specification of `format_query` (sql.py:802). Python uses
/// lookaround assertions around keywords which the `regex` crate does not
/// support; keyword candidates are matched without them and validated after
/// the match instead. The multi-word keywords are listed first, because the
/// regex crate picks the first alternative at a position (Python backtracks
/// into later alternatives when its lookahead fails — `or` inside `ORDER BY`).
static TOKEN_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"(?xi)",
        r"(?P<PAREN_OPEN>\()|",
        r"(?P<PAREN_CLOSE>\))|",
        r"(?P<LINE_COMMENT>--[^\n]*)|",
        r"(?P<STATEMENT_TERMINATOR>;)|",
        r"(?P<STRING_LITERAL>'[^']*')|",
        r#"(?P<QUOTED_IDENTIFIER>"[^"]*")|"#,
        r"(?P<KEYWORD>(?:group|order)\s+by|union(?:\s+all)?|insert\s+into|delete\s+from|",
        r"(?:(?:left|right|full|inner|cross)\s+)?(?:outer\s+)?join|",
        r"and|or|with|select|from|where|having|limit|offset|exists|values|returning|update|set)",
    ))
    .unwrap()
});

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.'
}

/// Port of `format_query` (sql.py:824): a naive, best-effort SQL query
/// formatter. The result is not meant to be "correct".
pub fn format_query(query: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut depth: i64 = 0; // current parenthesis nesting level
    let mut end = 0usize; // end of the previous token in `query`

    for caps in TOKEN_REGEX.captures_iter(query) {
        let whole = caps.get(0).expect("regex match");
        let kind = if caps.name("PAREN_OPEN").is_some() {
            "PAREN_OPEN"
        } else if caps.name("PAREN_CLOSE").is_some() {
            "PAREN_CLOSE"
        } else if caps.name("LINE_COMMENT").is_some() {
            "LINE_COMMENT"
        } else if caps.name("STATEMENT_TERMINATOR").is_some() {
            "STATEMENT_TERMINATOR"
        } else if caps.name("STRING_LITERAL").is_some() {
            "STRING_LITERAL"
        } else if caps.name("QUOTED_IDENTIFIER").is_some() {
            "QUOTED_IDENTIFIER"
        } else {
            "KEYWORD"
        };
        let token = whole.as_str();

        // finditer leaps between tokens and we manually grab the raw text we
        // skipped over
        line.push_str(&query[end..whole.start()]);
        end = whole.end();

        if kind == "KEYWORD" {
            // Python: (?<![\w.]) before and (?![\w.]) after the keyword
            let before_ok = query[..whole.start()].chars().rev().next().is_none_or(|c| !is_word_char(c));
            let after_ok = query[whole.end()..].chars().next().is_none_or(|c| !is_word_char(c));
            if before_ok && after_ok {
                // start a new line
                lines.push(std::mem::take(&mut line));
                let lowered = token.to_lowercase();
                // one level deeper for the conditions of a WHERE clause
                let extra_indent = i64::from(lowered == "and" || lowered == "or");
                let indent = depth + extra_indent;
                // like Python, `4 * indent * ' '` is empty for negative indent
                let spaces = " ".repeat((4 * indent).max(0) as usize);
                line = format!("{spaces}{}", token.split_whitespace().collect::<Vec<_>>().join(" "));
            } else {
                line.push_str(token);
            }
        } else if kind == "PAREN_OPEN" {
            depth += 1;
            line.push_str(token);
        } else if kind == "PAREN_CLOSE" {
            depth -= 1;
            line.push_str(token);
        } else {
            line.push_str(token);
        }
    }

    line.push_str(&query[end..]);
    lines.push(line);

    let result = lines.iter().map(|l| l.trim_end()).collect::<Vec<_>>().join("\n").trim().to_string();
    if result.ends_with(';') {
        result
    } else {
        result + ";"
    }
}

#[cfg(test)]
#[allow(deprecated)]
mod tests {
    use super::*;

    #[test]
    fn sql_format_and_composition() {
        let sql = SQL::format(
            "UPDATE TABLE %s SET %s",
            [
                SqlArg::Sql(SQL::identifier("res_partner").unwrap()),
                SqlArg::Sql(SQL::format(
                    "%s = %s",
                    [SqlArg::Sql(SQL::identifier("name").unwrap()), SqlArg::Value(Value::from("hello"))],
                )
                .unwrap()),
            ],
        )
        .unwrap();
        assert_eq!(sql.sql_tuple(), ("UPDATE TABLE \"res_partner\" SET \"name\" = %s".to_string(), vec![Value::from("hello")]));

        // plain parameters become %s placeholders, in order
        let sql = SQL::format(
            "a = %s AND b = %s AND c = %s",
            [SqlArg::Value(Value::from(1i64)), SqlArg::Value(Value::from("two")), SqlArg::Value(Value::from(3.5))],
        )
        .unwrap();
        assert_eq!(sql.sql_tuple(), ("a = %s AND b = %s AND c = %s".to_string(), vec![Value::from(1i64), Value::from("two"), Value::from(3.5)]));

        // `%%` is collapsed once at construction, like Python's `code % ()`
        // (even inside string literals: Python's % operator is SQL-unaware);
        // mogrify does not touch string literals, so the final SQL matches
        assert_eq!(SQL::new("foo LIKE 'a%%'").unwrap().query, "foo LIKE 'a%'");
        assert_eq!(
            odoo::sql_db::mogrify("foo LIKE 'a%'", &[]).unwrap(),
            "foo LIKE 'a%'"
        );
        // with arguments, the stored query keeps `%%` (one replace+format round
        // like the Python source); the base mogrify does not process string
        // literals, so a `%%` inside a literal with parameters stays doubled —
        // a documented deviation from psycopg2's Python-level formatting
        let sql = SQL::format("%s LIKE 'a%%'", [SqlArg::Value(Value::from("x"))]).unwrap();
        assert_eq!(sql.query, "%s LIKE 'a%%'");
        assert_eq!(odoo::sql_db::mogrify(&sql.query, &sql.params).unwrap(), "'x' LIKE 'a%%'");

        // validation errors, like Python's TypeError/ValueError
        assert!(SQL::new("a = %s").is_err()); // missing parameter
        assert!(SQL::format("a = %s", Vec::<SqlArg>::new()).is_err());
        assert!(SQL::format("a = %s b = %s", [SqlArg::Value(Value::from(1i64))]).is_err()); // too few
        assert!(SQL::new("a = 1 extra").is_ok());
        assert!(SQL::format("%d", Vec::<SqlArg>::new()).is_err()); // unsupported format char
        assert!(SQL::format("a = %(name)s", Vec::<SqlArg>::new()).is_err()); // requires a mapping
        assert!(SQL::new("50% off").is_err()); // incomplete format
    }

    #[test]
    fn sql_identifier_validation() {
        assert_eq!(SQL::identifier("res_partner").unwrap().query, "\"res_partner\"");
        assert_eq!(SQL::identifier("Table1").unwrap().query, "\"Table1\"");
        assert_eq!(SQL::identifier("table-name").unwrap().query, "\"table-name\"");
        assert_eq!(SQL::identifier_sub("t", "c").unwrap().query, "\"t\".\"c\"");
        // not a Python identifier, but matches IDENT_RE
        assert_eq!(SQL::identifier("1abc").unwrap().query, "\"1abc\"");
        assert!(SQL::identifier("tab le").is_err());
        assert!(SQL::identifier("$foo").is_err());
        assert!(SQL::identifier("").is_err());
    }

    #[test]
    fn sql_join() {
        // no arguments
        assert!(!SQL::new(", ").unwrap().join(Vec::<SqlArg>::new()).unwrap().is_truthy());
        // single SQL argument is returned as is
        let single = SQL::new("SELECT 1").unwrap();
        assert_eq!(single.clone().join([SqlArg::Sql(single.clone())]).unwrap(), single);
        // separator without parameters
        let joined = SQL::new(", ")
            .unwrap()
            .join([SqlArg::Sql(SQL::new("a").unwrap()), SqlArg::Sql(SQL::new("b").unwrap()), SqlArg::Value(Value::from(42i64))])
            .unwrap();
        assert_eq!(joined.query, "a, b, %s");
        assert_eq!(joined.params, vec![Value::from(42i64)]);
        // separator with parameters: args alternate with the separator
        let sep = SQL::format("/*%s*/", [SqlArg::Value(Value::from(7i64))]).unwrap();
        let joined = sep.join([SqlArg::Sql(SQL::new("a").unwrap()), SqlArg::Sql(SQL::new("b").unwrap())]).unwrap();
        assert_eq!(joined.query, "a/*%s*/b");
        assert_eq!(joined.params, vec![Value::from(7i64)]);
        // single plain parameter goes through the general path
        let joined = SQL::new(", ").unwrap().join([SqlArg::Value(Value::from("x"))]).unwrap();
        assert_eq!(joined.query, "%s");
        assert_eq!(joined.params, vec![Value::from("x")]);
    }

    #[test]
    fn sql_eq_hash_display() {
        let a = SQL::format("%s = %s", [SqlArg::Value(Value::from("x")), SqlArg::Value(Value::from(1i64))]).unwrap();
        let b = SQL::format("%s = %s", [SqlArg::Value(Value::from("x")), SqlArg::Value(Value::from(1i64))]).unwrap();
        let c = SQL::format("%s = %s", [SqlArg::Value(Value::from("x")), SqlArg::Value(Value::from(2i64))]).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
        let mut set = std::collections::HashSet::new();
        set.insert(a.clone());
        assert!(set.contains(&b));
        assert!(!set.contains(&c));
        assert_eq!(a.to_string(), "SQL('%s = %s', 'x', 1)");
        assert_eq!(SQL::new("").unwrap().to_string(), "SQL('')");
        assert!(SQL::new("").unwrap().is_truthy() == false);
        assert!(SQL::new("SELECT 1").unwrap().is_truthy());
    }

    #[test]
    fn format_named() {
        // SQL("a = %(x)s", x=1) == SQL("a = %s", 1)
        let sql = SQL::format_named("a = %(x)s AND b = %(y)s", &vals! {"x": 1i64, "y": "two"}).unwrap();
        assert_eq!(sql.query, "a = %s AND b = %s");
        assert_eq!(sql.params, vec![Value::from(1i64), Value::from("two")]);
        // the same name twice: the value is appended twice, in order of use
        let sql = SQL::format_named("%(x)s + %(x)s", &vals! {"x": 1i64}).unwrap();
        assert_eq!(sql.query, "%s + %s");
        assert_eq!(sql.params, vec![Value::from(1i64), Value::from(1i64)]);
        // a name that is not given: Python raises KeyError
        assert!(SQL::format_named("a = %(missing)s", &vals! {"x": 1i64}).is_err());
        // a literal % is escaped like everywhere in SQL()
        let sql = SQL::format_named("name LIKE %(pattern)s || '%%'", &vals! {"pattern": "a"}).unwrap();
        assert!(sql.query.ends_with("|| '%%'"));
    }

    #[test]
    fn escape_like() {
        assert_eq!(escape_like_value(r"a%b_c\d"), r"a\%b\_c\\d");
        assert_eq!(escape_like_value("plain"), "plain");
        assert_eq!(escape_psql(r"100%"), r"100\%");
    }

    #[test]
    fn reverse_order_clauses() {
        assert_eq!(reverse_order("name desc, id asc"), "name asc, id desc");
        assert_eq!(reverse_order("id"), "id desc");
        assert_eq!(reverse_order("ID   DESC"), "id asc");
    }

    #[test]
    fn identifier_truncation() {
        assert_eq!(make_identifier("short_name"), "short_name");
        let long = "a".repeat(70);
        let made = make_identifier(&long);
        assert_eq!(made.len(), 54 + 1 + 8);
        assert!(made.starts_with(&"a".repeat(54)));
        assert!(made[55..].chars().all(|c| c.is_ascii_hexdigit() || c == '_'));
        // crc32 sanity: the classic check value
        assert_eq!(crc32(b"123456789"), 0xCBF43926);
        assert_eq!(make_index_name("res_partner", "name"), "res_partner__name_index");
        let table = "a".repeat(60);
        assert_eq!(make_index_name(&table, "col").chars().count(), 63);
    }

    #[test]
    fn trigram_patterns() {
        assert_eq!(value_to_translated_trigram_pattern("ab"), "%");
        assert_eq!(value_to_translated_trigram_pattern("abc"), "%abc%");
        assert_eq!(value_to_translated_trigram_pattern("hello world"), "%hello world%");
        assert_eq!(value_to_translated_trigram_pattern("ab_cd"), "%ab\\_cd%");
        assert_eq!(value_to_translated_trigram_pattern("a\"b%c"), "%a\\\\\"b\\%c%");
        assert_eq!(pattern_to_translated_trigram_pattern("hello"), "%hello%");
        assert_eq!(pattern_to_translated_trigram_pattern("a%b"), "%");
        assert_eq!(pattern_to_translated_trigram_pattern("%hello%"), "%hello%");
        // both segments "ab"/"cd" are shorter than 3 characters
        assert_eq!(pattern_to_translated_trigram_pattern("abcdefgh_cd"), "%abcdefgh%");
        assert_eq!(pattern_to_translated_trigram_pattern(r#"a\"bc%d"#), "%a\\\\\"bc%");
    }

    #[test]
    fn query_formatting() {
        assert_eq!(
            format_query("SELECT a, b FROM t WHERE a = 1 AND b = 2 ORDER BY a LIMIT 10;"),
            "SELECT a, b\nFROM t\nWHERE a = 1\n    AND b = 2\nORDER BY a\nLIMIT 10;"
        );
        assert_eq!(
            format_query("SELECT * FROM (SELECT x FROM y) AS z;"),
            "SELECT *\nFROM (\n    SELECT x\n    FROM y) AS z;"
        );
        // no trailing semicolon: one is appended
        assert!(format_query("SELECT 1").ends_with(';'));
        // keywords inside identifiers or strings are not formatted
        assert_eq!(format_query("SELECT info_from, 'from x' FROM t"), "SELECT info_from, 'from x'\nFROM t;");
    }

    #[test]
    fn order_by_type_defaults() {
        assert_eq!(sql_order_by_type("int4"), 1);
        assert_eq!(sql_order_by_type("float8"), 9);
        assert_eq!(sql_order_by_type("unknown_type"), 16);
    }

    #[test]
    fn str_or_sql_display() {
        assert_eq!(StrOrSql::from("varchar").to_string(), "varchar");
        assert_eq!(StrOrSql::from(SQL::new("int4 USING x").unwrap()).to_string(), "int4 USING x");
    }
}

