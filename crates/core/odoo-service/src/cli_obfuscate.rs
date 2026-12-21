//! Port of `odoo/cli/obfuscate.py` (unit: cli-dev).
//!
//! The `Obfuscate` command enciphers (and deciphers) the data of a database
//! with `pgcrypto`'s `pgp_sym_encrypt`, column by column, driven by a list of
//! `table.column` pairs. The SQL is built with `odoo_tools::sql::SQL` (the
//! port of `odoo.tools.SQL`) and run through the cursor. The database work
//! itself needs PostgreSQL; everything around it (option parsing, field
//! collection rules, the shape of the produced statements) is checked without
//! a database in the tests.

use std::collections::BTreeSet;

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo::sql_db::Cursor;

use odoo_orm::registry::Registry;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use crate::cli_command::{ArgSpec, Namespace, format_help, parse_config, parse_known_args, prog_for};

/// The `description` of the Python `Obfuscate` command (the class docstring).
const DESCRIPTION: &str = "Obfuscate data in a given odoo database";

/// The fields obfuscated by default (`run`, obfuscate.py:176-205).
pub const DEFAULT_FIELDS: [(&str, &str); 28] = [
    ("mail_tracking_value", "old_value_char"),
    ("mail_tracking_value", "old_value_text"),
    ("mail_tracking_value", "new_value_char"),
    ("mail_tracking_value", "new_value_text"),
    ("res_partner", "name"),
    ("res_partner", "complete_name"),
    ("res_partner", "email"),
    ("res_partner", "phone"),
    ("res_partner", "mobile"),
    ("res_partner", "street"),
    ("res_partner", "street2"),
    ("res_partner", "city"),
    ("res_partner", "zip"),
    ("res_partner", "vat"),
    ("res_partner", "website"),
    ("res_country", "name"),
    ("mail_message", "subject"),
    ("mail_message", "email_from"),
    ("mail_message", "reply_to"),
    ("mail_message", "body"),
    ("crm_lead", "name"),
    ("crm_lead", "contact_name"),
    ("crm_lead", "partner_name"),
    ("crm_lead", "email_from"),
    ("crm_lead", "phone"),
    ("crm_lead", "mobile"),
    ("crm_lead", "website"),
    ("crm_lead", "description"),
];

/// The options of the "Obfuscate Configuration" OptionGroup (added to the
/// shared config parser in the Python source).
fn obfuscate_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::opt("pwd", None, "--pwd", "Cypher password"),
        ArgSpec::opt(
            "fields",
            None,
            "--fields",
            "List of table.columns to obfuscate/unobfuscate: table1.column1,table2.column1,table2.column2",
        ),
        ArgSpec::opt(
            "exclude",
            None,
            "--exclude",
            "List of table.columns to exclude from obfuscate/unobfuscate: table1.column1,table2.column1,table2.column2",
        ),
        ArgSpec::opt("file", None, "--file", "File containing the list of table.columns to obfuscate/unobfuscate"),
        ArgSpec::flag("unobfuscate", None, "--unobfuscate", ""),
        ArgSpec::flag(
            "allfields",
            None,
            "--allfields",
            "Used in unobfuscate mode, try to unobfuscate all fields. Cannot be used in obfuscate mode. Slower than specifying fields.",
        ),
        ArgSpec::flag("vacuum", None, "--vacuum", "Vacuum database after unobfuscating"),
        ArgSpec::flag(
            "pertablecommit",
            None,
            "--pertablecommit",
            "Commit after each table instead of a big transaction",
        ),
        ArgSpec::flag(
            "yes",
            Some('y'),
            "--yes",
            "Don't ask for manual confirmation. Use it carefully as the obfuscate method is not considered as safe to transfer anonymous datas to a third party.",
        ),
    ]
}

/// The kind of a column `check_field` accepts (`'string'` / `'json'` in the
/// Python source; `False` for the rest).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    /// A `text` / `varchar` column ("Doesn't work for selection fields ...").
    String,
    /// A `jsonb` column: every key is enciphered separately.
    Json,
}

/// The mapping of `check_field`: the `udt_name` of the column to its kind,
/// `None` when the column cannot be obfuscated.
fn field_kind(udt_name: &str) -> Option<FieldKind> {
    match udt_name {
        "text" | "varchar" => Some(FieldKind::String),
        "jsonb" => Some(FieldKind::Json),
        _ => None,
    }
}

/// `tuple(f.split('.'))` of a `--fields`/`--file` entry: a `table.column`
/// pair. Python builds a tuple of any arity and fails when it is unpacked
/// later (`check_field(f[0], f[1])` for a single component, `for t, f in
/// fields` for three or more); the port fails at the same place with the same
/// message.
fn parse_field_spec(spec: &str) -> OdooResult<(String, String)> {
    let parts: Vec<&str> = spec.split('.').collect();
    match parts.len() {
        2 => Ok((parts[0].to_string(), parts[1].to_string())),
        1 => Err(OdooError::internal("tuple index out of range")),
        _ => Err(OdooError::internal("too many values to unpack (expected 2)")),
    }
}

/// The components of an `--exclude` entry, parsed leniently like Python's
/// `tuple(f.split('.'))` (a malformed entry simply never matches a field).
fn parse_field_parts(spec: &str) -> Vec<String> {
    spec.split('.').map(str::to_string).collect()
}

/// The field list of `run` (obfuscate.py:176-219): the hardcoded fields, plus
/// `--fields`, plus the `--file` lines, minus `--exclude`. `--allfields`
/// ignores `--fields` and `--exclude` (with an error log); the fields are
/// then replaced by `get_all_fields()` by the caller.
fn collect_fields(
    fields_opt: Option<&str>,
    file_opt: Option<&str>,
    exclude_opt: Option<&str>,
    allfields: bool,
) -> OdooResult<Vec<(String, String)>> {
    let mut fields: Vec<(String, String)> = DEFAULT_FIELDS.iter().map(|(t, f)| (t.to_string(), f.to_string())).collect();
    match fields_opt {
        Some(spec) if !allfields => {
            for item in spec.split(',') {
                fields.push(parse_field_spec(item)?);
            }
        }
        Some(_) => log::error!("--allfields option is set, ignoring --fields option"),
        None => {}
    }
    if let Some(path) = file_opt {
        // with open(opt.file, encoding='utf-8') as f:
        let content = std::fs::read_to_string(path)?;
        for line in content.lines() {
            fields.push(parse_field_spec(line.trim())?);
        }
    }
    match exclude_opt {
        Some(spec) if !allfields => {
            let excluded: Vec<Vec<String>> = spec.split(',').map(parse_field_parts).collect();
            fields.retain(|field| !excluded.contains(&vec![field.0.clone(), field.1.clone()]));
        }
        Some(_) => log::error!("--allfields option is set, ignoring --exclude option"),
        None => {}
    }
    Ok(fields)
}

/// The `tables` mapping of `run` (obfuscate.py:233-237): per table, the set
/// of columns to process — a `BTreeSet` where Python has an unordered `set`.
/// The `ir_` tables (the ORM's own) and names with a dot are skipped.
fn group_tables(fields: &[(String, String)]) -> IndexMap<String, BTreeSet<String>> {
    let mut tables: IndexMap<String, BTreeSet<String>> = IndexMap::new();
    for (table, field) in fields {
        // if t[0:3] != 'ir_' and '.' not in t:
        let prefix: String = table.chars().take(3).collect();
        if prefix != "ir_" && !table.contains('.') {
            tables.entry(table.clone()).or_default().insert(field.clone());
        }
    }
    tables
}

/// `input(prompt)`: print the prompt and read a line from stdin. (An EOF
/// gives an empty line here, while Python raises `EOFError` — the port then
/// ends quietly where Python errors out.)
fn input(prompt: &str) -> OdooResult<String> {
    use std::io::Write;
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

/// The two checks of `confirm_not_secure`: the 'Y' answer and the database
/// name typed in uppercase.
fn confirmed(conf_y: &str, conf_db: &str, dbname: &str) -> bool {
    conf_y.to_uppercase() == "Y" && dbname.to_uppercase() == conf_db
}

/// The signature shared by [`Obfuscate::cypher_string`] and
/// [`Obfuscate::uncypher_string`] (the `cyph_fct` of `convert_table`).
type CypherFn = fn(SQL, &str) -> OdooResult<SQL>;

/// `class Obfuscate(Command)`: obfuscate data in a given odoo database. The
/// command holds the cursor of the database being processed (`self.cr`, set
/// by `run`) and its name (`self.dbname`).
struct Obfuscate {
    dbname: Option<String>,
    cr: Option<Cursor>,
}

impl Obfuscate {
    /// `_ensure_cr`: the database cursor every method needs.
    fn ensure_cr(&self) -> OdooResult<&Cursor> {
        self.cr.as_ref().ok_or_else(|| OdooError::internal("No database connection"))
    }

    /// `begin`: open the work and make sure `pgcrypto` is available.
    async fn begin(&self) -> OdooResult<()> {
        let cr = self.ensure_cr()?;
        cr.execute("begin work", &[]).await?;
        cr.execute("CREATE EXTENSION IF NOT EXISTS pgcrypto", &[]).await
    }

    /// `commit`.
    async fn commit(&self) -> OdooResult<()> {
        self.ensure_cr()?.commit().await
    }

    /// `rollback`.
    async fn rollback(&self) -> OdooResult<()> {
        self.ensure_cr()?.rollback().await
    }

    /// `set_pwd(pwd)`: store the password used to encipher the datas.
    async fn set_pwd(&self, pwd: &str) -> OdooResult<()> {
        self.ensure_cr()?
            .execute(
                "INSERT INTO ir_config_parameter (key, value) VALUES ('odoo_cyph_pwd', 'odoo_cyph_'||encode(pgp_sym_encrypt(%s, %s), 'base64')) ON CONFLICT(key) DO NOTHING",
                &[Value::from(pwd), Value::from(pwd)],
            )
            .await
    }

    /// `check_pwd(pwd)`: whether the password is valid — the recorded marker
    /// decrypts back to it, or there is no marker yet. Any error gives
    /// `false` (Python catches the exception and logs it).
    async fn check_pwd(&self, pwd: &str) -> OdooResult<bool> {
        match self.check_pwd_inner(pwd).await {
            Ok(valid) => Ok(valid),
            Err(err) => {
                log::error!("Error checking password: {err}");
                Ok(false)
            }
        }
    }

    /// The body of [`Obfuscate::check_pwd`], without the `except`.
    async fn check_pwd_inner(&self, pwd: &str) -> OdooResult<bool> {
        let cr = self.ensure_cr()?;
        // uncypher_pwd = self.uncypher_string(SQL.identifier('value'), pwd)
        let uncypher_pwd = Self::uncypher_string(SQL::identifier("value")?, pwd)?;
        // query = SQL("SELECT %s FROM ir_config_parameter WHERE key='odoo_cyph_pwd'", uncypher_pwd)
        let query = SQL::format(
            "SELECT %s FROM ir_config_parameter WHERE key='odoo_cyph_pwd'",
            [SqlArg::Sql(uncypher_pwd)],
        )?;
        cr.execute_sql(&query).await?;
        // rowcount == 0 (no marker) or the decrypted value matches
        let rowcount = cr.rowcount().await;
        if rowcount == 0 {
            return Ok(true);
        }
        if rowcount == 1 {
            if let Some(row) = cr.fetchone().await? {
                if row[0].py_eq(&Value::from(pwd)) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// `clear_pwd`: remove the password marker.
    async fn clear_pwd(&self) -> OdooResult<()> {
        self.ensure_cr()?
            .execute("DELETE FROM ir_config_parameter WHERE key='odoo_cyph_pwd' ", &[])
            .await
    }

    /// `cypher_string(sql_field, password)`: encipher a value, keeping the
    /// already enciphered ones (the `odoo_cyph_` prefix). The named arguments
    /// of the Python source (`%(field_name)s`, `%(pwd)s`) are spelled out in
    /// positional order here — `SQL::format_named` only takes plain values,
    /// while `field_name` is an SQL term.
    fn cypher_string(sql_field: SQL, password: &str) -> OdooResult<SQL> {
        SQL::format(
            "CASE WHEN starts_with(%s, 'odoo_cyph_') THEN %s ELSE 'odoo_cyph_'||encode(pgp_sym_encrypt(%s, %s), 'base64') END",
            [
                SqlArg::Sql(sql_field.clone()),
                SqlArg::Sql(sql_field.clone()),
                SqlArg::Sql(sql_field),
                SqlArg::Value(Value::from(password)),
            ],
        )
    }

    /// `uncypher_string(sql_field, password)`: decipher a value, keeping the
    /// plain ones.
    fn uncypher_string(sql_field: SQL, password: &str) -> OdooResult<SQL> {
        SQL::format(
            "CASE WHEN starts_with(%s, 'odoo_cyph_') THEN pgp_sym_decrypt(decode(substring(%s, 11)::text, 'base64'), %s) ELSE %s END",
            [
                SqlArg::Sql(sql_field.clone()),
                SqlArg::Sql(sql_field.clone()),
                SqlArg::Value(Value::from(password)),
                SqlArg::Sql(sql_field),
            ],
        )
    }

    /// `check_field(table, field)`: the kind of the column, `None` (Python
    /// `False`) when it cannot be obfuscated.
    async fn check_field(&self, table: &str, field: &str) -> OdooResult<Option<FieldKind>> {
        let cr = self.ensure_cr()?;
        let query = "SELECT udt_name FROM information_schema.columns WHERE table_name=%s AND column_name=%s AND table_schema = current_schema";
        cr.execute(query, &[Value::from(table), Value::from(field)]).await?;
        if cr.rowcount().await == 1 {
            if let Some(res) = cr.fetchone().await? {
                return Ok(field_kind(res[0].as_str().unwrap_or_default()));
            }
        }
        Ok(None)
    }

    /// `get_all_fields()`: every text/varchar/jsonb column of the schema that
    /// is not an `ir_` table, ordered by table then column.
    async fn get_all_fields(&self) -> OdooResult<Vec<(String, String)>> {
        let cr = self.ensure_cr()?;
        let query = "SELECT table_name, column_name FROM information_schema.columns WHERE table_schema = current_schema AND udt_name IN ('text', 'varchar', 'jsonb') AND NOT table_name LIKE 'ir_%' ORDER BY 1,2";
        cr.execute(query, &[]).await?;
        let rows = cr.fetchall().await?;
        Ok(rows.into_iter().map(|row| (row[0].to_string(), row[1].to_string())).collect())
    }

    /// The distinct keys of a jsonb column (`select distinct
    /// jsonb_object_keys(...)` of the `json` branch of `convert_table`).
    async fn json_keys(&self, table: &str, sql_field: &SQL) -> OdooResult<Vec<String>> {
        let cr = self.ensure_cr()?;
        let query = SQL::format(
            "select distinct jsonb_object_keys(%s) as key from %s",
            [SqlArg::Sql(sql_field.clone()), SqlArg::Sql(SQL::identifier(table)?)],
        )?;
        cr.execute_sql(&query).await?;
        let keys = cr.fetchall().await?;
        Ok(keys.into_iter().map(|row| row[0].to_string()).collect())
    }

    /// `convert_table(table, fields, pwd, with_commit=False, unobfuscate=False)`:
    /// encipher (or decipher, when `unobfuscate`) the given columns of the
    /// table in one UPDATE.
    async fn convert_table(
        &self,
        table: &str,
        fields: &BTreeSet<String>,
        pwd: &str,
        with_commit: bool,
        unobfuscate: bool,
    ) -> OdooResult<()> {
        let cr = self.ensure_cr()?;
        // cyph_fct = self.uncypher_string if unobfuscate else self.cypher_string
        let cypher: CypherFn = if unobfuscate { Self::uncypher_string } else { Self::cypher_string };
        let mut cypherings: Vec<SQL> = Vec::new();

        for field in fields {
            let field_type = self.check_field(table, field).await?;
            let sql_field = SQL::identifier(field)?;
            if field_type == Some(FieldKind::String) {
                let cypher_query = cypher(sql_field.clone(), pwd)?;
                cypherings.push(SQL::format("%s=%s", [SqlArg::Sql(SQL::identifier(field)?), SqlArg::Sql(cypher_query)])?);
            } else if field_type == Some(FieldKind::Json) {
                // List every key
                // Loop on keys
                // Nest the jsonb_set calls to update all values at once
                // Do not create the key in json if doesn't exist
                let keys = self.json_keys(table, &sql_field).await?;
                let new_field_value = json_cypherings(cypher, &sql_field, &keys, pwd)?;
                cypherings.push(SQL::format("%s=%s", [SqlArg::Sql(sql_field), SqlArg::Sql(new_field_value)])?);
            }
        }

        if !cypherings.is_empty() {
            let query = update_sql(table, cypherings)?;
            cr.execute_sql(&query).await?;
            if with_commit {
                self.commit().await?;
                self.begin().await?;
            }
        }
        Ok(())
    }

    /// `confirm_not_secure()`: the two manual confirmations. `Ok(false)` when
    /// the user gave up (Python: `rollback()` then `sys.exit(0)`).
    fn confirm_not_secure(&self) -> OdooResult<bool> {
        log::info!("The obfuscate method is not considered as safe to transfer anonymous datas to a third party.");
        let dbname = self.dbname.as_deref().unwrap_or_default();
        let conf_y = input(&format!(
            "This will alter data in the database {dbname} and can lead to a data loss. Would you like to proceed [y/N]? "
        ))?;
        let conf_db = input(&format!(
            "Please type your database name ({dbname}) in UPPERCASE to confirm you understand this operation is not considered secure : "
        ))?;
        Ok(confirmed(&conf_y, &conf_db, dbname))
    }

    /// The `with self.registry.cursor() as cr:` body of `run`
    /// (obfuscate.py:172-260). The returned code is the `sys.exit` code the
    /// Python source ends with (always 0 on this path).
    async fn work(&mut self, opt: &Namespace, pwd: &str) -> OdooResult<i32> {
        self.begin().await?;
        let unobfuscate = opt.flag("unobfuscate");
        let allfields = opt.flag("allfields");
        // if self.check_pwd(opt.pwd):
        if self.check_pwd(pwd).await? {
            // The hardcoded fields, plus --fields/--file, minus --exclude.
            let mut fields = collect_fields(opt.str("fields"), opt.str("file"), opt.str("exclude"), allfields)?;
            if allfields {
                // fields = self.get_all_fields()
                fields = self.get_all_fields().await?;
            } else {
                // invalid_fields = [f for f in fields if not self.check_field(f[0], f[1])]
                let mut invalid_fields = Vec::new();
                for (table, field) in &fields {
                    if self.check_field(table, field).await?.is_none() {
                        invalid_fields.push((table.clone(), field.clone()));
                    }
                }
                if !invalid_fields.is_empty() {
                    let names = invalid_fields.iter().map(|(t, f)| format!("{t}.{f}")).collect::<Vec<_>>().join(", ");
                    log::error!("Invalid fields: {names}");
                    fields.retain(|field| !invalid_fields.contains(field));
                }
            }

            // if not opt.unobfuscate and not opt.yes: self.confirm_not_secure()
            if !unobfuscate && !opt.flag("yes") && !self.confirm_not_secure()? {
                self.rollback().await?;
                return Ok(0);
            }

            log::info!(
                "Processing fields: {}",
                fields.iter().map(|(t, f)| format!("{t}.{f}")).collect::<Vec<_>>().join(", ")
            );
            let tables = group_tables(&fields);

            if unobfuscate {
                log::info!("Unobfuscating datas");
                for (table, table_fields) in &tables {
                    log::info!("Unobfuscating table {table}");
                    self.convert_table(table, table_fields, pwd, opt.flag("pertablecommit"), true).await?;
                }
                if opt.flag("vacuum") {
                    log::info!("Vacuuming obfuscated tables");
                    let cr = self.ensure_cr()?;
                    for table in tables.keys() {
                        log::debug!("Vacuuming table {table}");
                        let query = SQL::format("VACUUM FULL %s", [SqlArg::Sql(SQL::identifier(table)?)])?;
                        cr.execute_sql(&query).await?;
                    }
                }
                self.clear_pwd().await?;
            } else {
                log::info!("Obfuscating datas");
                self.set_pwd(pwd).await?;
                for (table, table_fields) in &tables {
                    log::info!("Obfuscating table {table}");
                    self.convert_table(table, table_fields, pwd, opt.flag("pertablecommit"), false).await?;
                }
            }
            self.commit().await?;
        } else {
            self.rollback().await?;
        }
        Ok(0)
    }
}

/// The nested `jsonb_set` update of a jsonb column (the `json` branch of
/// `convert_table`): one nesting level per key, enciphering the value of each
/// key without creating the missing ones.
fn json_cypherings(cypher: CypherFn, sql_field: &SQL, keys: &[String], pwd: &str) -> OdooResult<SQL> {
    let mut new_field_value = sql_field.clone();
    for key in keys {
        let key_value = SqlArg::Value(Value::from(key.as_str()));
        let cypher_query = cypher(SQL::format("%s->>%s", [SqlArg::Sql(sql_field.clone()), key_value])?, pwd)?;
        new_field_value = SQL::format(
            "jsonb_set(%s, array[%s], to_jsonb(%s)::jsonb, FALSE)",
            [SqlArg::Sql(new_field_value), SqlArg::Value(Value::from(key.as_str())), SqlArg::Sql(cypher_query)],
        )?;
    }
    Ok(new_field_value)
}

/// The `UPDATE table SET ...` of `convert_table`.
fn update_sql(table: &str, cypherings: Vec<SQL>) -> OdooResult<SQL> {
    let assignments = SQL::new(",")?.join(cypherings.into_iter().map(SqlArg::Sql))?;
    SQL::format("UPDATE %s SET %s", [SqlArg::Sql(SQL::identifier(table)?), SqlArg::Sql(assignments)])
}

/// `Obfuscate.run(cmdargs)`.
pub async fn run(args: Vec<String>) -> i32 {
    if args.is_empty() {
        // sys.exit(parser.print_help()) — print_help returns None, exit 0
        print!("{}", format_help(&obfuscate_arg_specs(), &prog_for("obfuscate"), DESCRIPTION));
        return 0;
    }
    match run_obfuscate(args).await {
        Ok(code) => code,
        // except Exception as e: sys.exit("ERROR: %s" % e) — the message on
        // stderr, exit code 1.
        Err(err) => {
            eprintln!("ERROR: {err}");
            1
        }
    }
}

async fn run_obfuscate(cmdargs: Vec<String>) -> OdooResult<i32> {
    let specs = obfuscate_arg_specs();
    // opt = config.parse_config(cmdargs, setup_logging=True): the obfuscate
    // options live in the shared optparse parser of Python's config manager;
    // they are pre-parsed here and the server options are forwarded.
    let opt = match parse_known_args(&specs, &cmdargs) {
        Ok(opt) => opt,
        Err(err) => {
            eprintln!("{err}");
            return Ok(2);
        }
    };
    if let Err(err) = parse_config(&opt.unknown) {
        eprintln!("{err}");
        return Ok(2);
    }

    // if not opt.pwd: sys.exit("ERROR: --pwd is required")
    let Some(pwd) = opt.str("pwd").filter(|pwd| !pwd.is_empty()) else {
        log::error!("--pwd is required");
        return Err(OdooError::internal("--pwd is required"));
    };
    let pwd = pwd.to_string();
    // if opt.allfields and not opt.unobfuscate:
    if opt.flag("allfields") && !opt.flag("unobfuscate") {
        log::error!("--allfields can only be used in unobfuscate mode");
        return Err(OdooError::internal("--allfields can only be used in unobfuscate mode"));
    }
    // if not opt.db_name: sys.exit("ERROR: Obfuscate command needs a database name...")
    let dbnames = odoo::config::config().db_name.clone().unwrap_or_default();
    if dbnames.is_empty() {
        log::error!("Obfuscate command needs a database name. Use \"-d\" argument");
        return Err(OdooError::internal(
            "Obfuscate command needs a database name. Use \"-d\" argument",
        ));
    }
    if dbnames.len() > 1 {
        log::error!("-d/--database has multiple databases, please provide a single one");
        return Err(OdooError::internal(
            "-d/--database has multiple databases, please provide a single one",
        ));
    }
    // self.dbname = config['db_name'][0]
    let dbname = dbnames[0].clone();

    let mut command = Obfuscate { dbname: Some(dbname.clone()), cr: None };
    // self.registry = Registry(self.dbname)
    let registry = Registry::get_or_new(&dbname)?;
    // with self.registry.cursor() as cr: — commit on a normal exit, rollback
    // on error, close either way.
    let cr = registry.cursor(false).await?;
    command.cr = Some(cr.clone());
    let result = command.work(&opt, &pwd).await;
    match &result {
        Ok(_) => {
            let _ = cr.commit().await;
        }
        Err(_) => {
            let _ = cr.rollback().await;
        }
    }
    let _ = cr.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn parse(items: &[&str]) -> Namespace {
        let argv: Vec<String> = items.iter().map(|s| s.to_string()).collect();
        parse_known_args(&obfuscate_arg_specs(), &argv).unwrap()
    }

    #[test]
    fn options_are_parsed_and_server_options_forwarded() {
        let opt = parse(&["-d", "base", "--pwd", "s3cr3t", "--fields", "a.b,c.d", "--unobfuscate", "-y", "--vacuum"]);
        assert_eq!(opt.str("pwd"), Some("s3cr3t"));
        assert_eq!(opt.str("fields"), Some("a.b,c.d"));
        assert!(opt.flag("unobfuscate"));
        assert!(opt.flag("yes"));
        assert!(opt.flag("vacuum"));
        assert!(!opt.flag("pertablecommit"));
        assert!(!opt.flag("allfields"));
        // '-d' is not an obfuscate option: it goes to config.parse_config
        assert_eq!(opt.unknown, args(&["-d", "base"]));

        let opt = parse(&[]);
        assert_eq!(opt.str("pwd"), None);
        assert_eq!(opt.str("fields"), None);
    }

    #[test]
    fn run_without_arguments_prints_the_help() {
        // sys.exit(parser.print_help()) — exit code 0
        assert_eq!(futures::executor::block_on(run(Vec::new())), 0);
    }

    #[test]
    fn field_specs_are_table_column_pairs() {
        assert_eq!(parse_field_spec("res_partner.name").unwrap(), ("res_partner".to_string(), "name".to_string()));
        // a single component: Python fails unpacking the 1-tuple
        let err = parse_field_spec("res_partner").unwrap_err().to_string();
        assert_eq!(err, "tuple index out of range");
        // three components: Python fails unpacking in the fields loop
        let err = parse_field_spec("a.b.c").unwrap_err().to_string();
        assert_eq!(err, "too many values to unpack (expected 2)");
        // the exclusion list is parsed leniently instead
        assert_eq!(parse_field_parts("a.b.c"), vec!["a".to_string(), "b".to_string(), "c".to_string()]);
    }

    #[test]
    fn collect_fields_starts_from_the_default_list() {
        let fields = collect_fields(None, None, None, false).unwrap();
        assert_eq!(fields.len(), DEFAULT_FIELDS.len());
        assert!(fields.contains(&("res_partner".to_string(), "email".to_string())));
        assert!(fields.contains(&("crm_lead".to_string(), "description".to_string())));
    }

    #[test]
    fn collect_fields_adds_and_removes_entries() {
        // --fields appends
        let fields = collect_fields(Some("custom_table.name,other.json_col"), None, None, false).unwrap();
        assert_eq!(fields.len(), DEFAULT_FIELDS.len() + 2);
        assert!(fields.contains(&("custom_table".to_string(), "name".to_string())));
        assert!(fields.contains(&("other".to_string(), "json_col".to_string())));

        // --exclude removes (by table.column pair)
        let fields = collect_fields(None, None, Some("res_partner.email,crm_lead.description"), false).unwrap();
        assert_eq!(fields.len(), DEFAULT_FIELDS.len() - 2);
        assert!(!fields.contains(&("res_partner".to_string(), "email".to_string())));

        // a malformed exclusion entry never matches (it is parsed leniently)
        let fields = collect_fields(None, None, Some("no_dot_here"), false).unwrap();
        assert_eq!(fields.len(), DEFAULT_FIELDS.len());

        // --allfields ignores --fields and --exclude, with an error log
        let fields = collect_fields(Some("a.b"), None, Some("res_partner.email"), true).unwrap();
        assert_eq!(fields.len(), DEFAULT_FIELDS.len());

        // --file adds one entry per line, trimmed
        let root = std::env::temp_dir().join(format!(
            "odoo_cli_obfuscate_test_{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("fields.txt");
        std::fs::write(&path, "extra.value\n  trimmed.col  \n").unwrap();
        let fields = collect_fields(None, Some(path.to_str().unwrap()), None, false).unwrap();
        assert_eq!(fields.len(), DEFAULT_FIELDS.len() + 2);
        assert!(fields.contains(&("extra".to_string(), "value".to_string())));
        assert!(fields.contains(&("trimmed".to_string(), "col".to_string())));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tables_are_grouped_and_ir_tables_skipped() {
        let fields = vec![
            ("res_partner".to_string(), "name".to_string()),
            ("res_partner".to_string(), "email".to_string()),
            ("ir_attachment".to_string(), "name".to_string()),
            ("a.b".to_string(), "c".to_string()),
            ("i".to_string(), "x".to_string()),
        ];
        let tables = group_tables(&fields);
        // the `ir_` prefix check is t[0:3] != 'ir_' in Python
        assert_eq!(tables.len(), 2, "{tables:?}");
        let partner = &tables["res_partner"];
        assert_eq!(partner.iter().collect::<Vec<_>>(), vec!["email", "name"]); // BTreeSet order
    }

    #[test]
    fn column_kinds() {
        assert_eq!(field_kind("text"), Some(FieldKind::String));
        assert_eq!(field_kind("varchar"), Some(FieldKind::String));
        assert_eq!(field_kind("jsonb"), Some(FieldKind::Json));
        assert_eq!(field_kind("int4"), None);
        assert_eq!(field_kind("bytea"), None);
    }

    #[test]
    fn cypher_sql_keeps_the_already_enciphered_values() {
        let sql = Obfuscate::cypher_string(SQL::identifier("name").unwrap(), "s3cr3t").unwrap();
        let (code, params) = sql.sql_tuple();
        assert_eq!(
            code,
            "CASE WHEN starts_with(\"name\", 'odoo_cyph_') THEN \"name\" ELSE \
             'odoo_cyph_'||encode(pgp_sym_encrypt(\"name\", %s), 'base64') END"
        );
        assert_eq!(params, vec![Value::from("s3cr3t")]);
    }

    #[test]
    fn uncypher_sql_keeps_the_plain_values() {
        let sql = Obfuscate::uncypher_string(SQL::identifier("value").unwrap(), "s3cr3t").unwrap();
        let (code, params) = sql.sql_tuple();
        assert_eq!(
            code,
            "CASE WHEN starts_with(\"value\", 'odoo_cyph_') THEN \
             pgp_sym_decrypt(decode(substring(\"value\", 11)::text, 'base64'), %s) ELSE \"value\" END"
        );
        assert_eq!(params, vec![Value::from("s3cr3t")]);
    }

    #[test]
    fn json_columns_nest_one_jsonb_set_per_key() {
        let sql_field = SQL::identifier("body").unwrap();
        let sql = json_cypherings(Obfuscate::cypher_string, &sql_field, &["key1".to_string(), "key2".to_string()], "pwd").unwrap();
        let (code, params) = sql.sql_tuple();
        // jsonb_set(jsonb_set("body", array['key1'], ...), array['key2'], ...)
        assert!(code.starts_with("jsonb_set(jsonb_set(\"body\", array[%s], to_jsonb("), "{code}");
        assert!(code.ends_with("FALSE)"), "{code}");
        // the keys travel as parameters: each nesting level contributes
        // array['key'], the three CASE occurrences of the key and the password
        assert_eq!(
            params,
            vec![
                Value::from("key1"),
                Value::from("key1"),
                Value::from("key1"),
                Value::from("key1"),
                Value::from("pwd"),
                Value::from("key2"),
                Value::from("key2"),
                Value::from("key2"),
                Value::from("key2"),
                Value::from("pwd"),
            ]
        );
        // no key at all: the field is assigned to itself
        let sql = json_cypherings(Obfuscate::uncypher_string, &sql_field, &[], "pwd").unwrap();
        assert_eq!(sql.sql_tuple(), ("\"body\"".to_string(), Vec::new()));
    }

    #[test]
    fn update_statement_assembles_the_assignments() {
        let field = SQL::identifier("name").unwrap();
        let assignments = vec![
            SQL::format("%s=%s", [SqlArg::Sql(SQL::identifier("a").unwrap()), SqlArg::Sql(field.clone())]).unwrap(),
            SQL::format("%s=%s", [SqlArg::Sql(SQL::identifier("b").unwrap()), SqlArg::Sql(field.clone())]).unwrap(),
        ];
        let sql = update_sql("res_partner", assignments).unwrap();
        let (code, _) = sql.sql_tuple();
        // SQL(',').join(...) puts no space around the separator
        assert_eq!(code, "UPDATE \"res_partner\" SET \"a\"=\"name\",\"b\"=\"name\"");
    }

    #[test]
    fn run_rejects_a_missing_password() {
        // --pwd is checked before any database is opened
        assert_eq!(futures::executor::block_on(run(args(&["--fields", "a.b"]))), 1);
        // an empty password is falsy, like Python's `if not opt.pwd:`
        assert_eq!(futures::executor::block_on(run(args(&["--pwd", ""]))), 1);
    }

    #[test]
    fn run_rejects_allfields_in_obfuscate_mode() {
        assert_eq!(futures::executor::block_on(run(args(&["--pwd", "x", "--allfields"]))), 1);
        // ... and is accepted in unobfuscate mode (which then needs a database)
        assert_eq!(
            futures::executor::block_on(run(args(&["--pwd", "x", "--allfields", "--unobfuscate"]))),
            1 // "Obfuscate command needs a database name"
        );
    }

    #[test]
    fn run_rejects_missing_and_multiple_databases() {
        // no -d at all
        assert_eq!(futures::executor::block_on(run(args(&["--pwd", "x"]))), 1);
        // several -d
        assert_eq!(futures::executor::block_on(run(args(&["--pwd", "x", "-d", "a,b"]))), 1);
    }

    #[test]
    fn confirmations_need_y_and_the_uppercase_database_name() {
        assert!(confirmed("Y", "BASE", "base"));
        assert!(confirmed("y", "BASE", "base")); // conf_y.upper()
        assert!(!confirmed("n", "BASE", "base"));
        assert!(!confirmed("Y", "base", "base")); // conf_db must be uppercase
        assert!(!confirmed("Y", "OTHER", "base"));
    }
}
