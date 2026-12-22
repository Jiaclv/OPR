//! Port of `odoo/addons/base/models/ir_sequence.py` (unit base-ir-misc).
//!
//! The module-level helpers (`_create_sequence`, `_drop_sequences`,
//! `_alter_sequence`, `_select_nextval`, `_update_nogap`, `_predict_nextval`)
//! are free functions like in Python; the pieces of `_get_prefix_suffix` /
//! `get_next_char` that do not need the ORM are factored into pure functions
//! (`interpolation_dict`, `interpolate`, `interpolate_prefix_suffix`,
//! `padded_number`) so they can be tested without a database.

use chrono::{NaiveDate, NaiveDateTime, Utc};
use odoo::sql_db::Cursor;
use odoo_orm::fields_temporal;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

// ---------------------------------------------------------------------------
// Module-level helpers (ir_sequence.py:12-81)
// ---------------------------------------------------------------------------

/// `_create_sequence(cr, seq_name, number_increment, number_next)`
/// (ir_sequence.py:12): create a PostgreSQL sequence.
async fn _create_sequence(cr: &Cursor, seq_name: &str, number_increment: i64, number_next: i64) -> OdooResult<()> {
    if number_increment == 0 {
        return Err(OdooError::user("Step must not be zero."));
    }
    let sql = SQL::format(
        "CREATE SEQUENCE %s INCREMENT BY %s START WITH %s",
        [SQL::identifier(seq_name)?.into(), SqlArg::from(number_increment), SqlArg::from(number_next)],
    )?;
    cr.execute_sql(&sql).await
}

/// `_drop_sequences(cr, seq_names)` (ir_sequence.py:20): drop the PostgreSQL
/// sequences if they exist.
async fn _drop_sequences(cr: &Cursor, seq_names: &[String]) -> OdooResult<()> {
    if seq_names.is_empty() {
        return Ok(());
    }
    let identifiers = seq_names
        .iter()
        .map(|name| SQL::identifier(name))
        .collect::<OdooResult<Vec<SQL>>>()?;
    let names = SQL::new(", ")?.join(identifiers.into_iter().map(SqlArg::Sql))?;
    // RESTRICT is the default; it prevents dropping the sequence if an
    // object depends on it.
    let sql = SQL::format("DROP SEQUENCE IF EXISTS %s RESTRICT", [SqlArg::Sql(names)])?;
    cr.execute_sql(&sql).await
}

/// `_alter_sequence(cr, seq_name, number_increment=None, number_next=None)`
/// (ir_sequence.py:30): alter a PostgreSQL sequence.
async fn _alter_sequence(
    cr: &Cursor,
    seq_name: &str,
    number_increment: Option<i64>,
    number_next: Option<i64>,
) -> OdooResult<()> {
    if number_increment == Some(0) {
        return Err(OdooError::user("Step must not be zero."));
    }
    cr.execute(
        "SELECT relname FROM pg_class \
         WHERE relkind = %s AND relname = %s \
           AND relnamespace = current_schema::regnamespace",
        &[v!("S"), v!(seq_name)],
    )
    .await?;
    if cr.fetchone().await?.is_none() {
        // sequence is not created yet, we're inside create() so ignore it, will be set later
        return Ok(());
    }
    let statement = SQL::format(
        "ALTER SEQUENCE %s%s%s",
        [
            SqlArg::Sql(SQL::identifier(seq_name)?),
            match number_increment {
                Some(increment) => SqlArg::Sql(SQL::format(" INCREMENT BY %s", [SqlArg::from(increment)])?),
                None => SqlArg::Sql(SQL::new("")?),
            },
            match number_next {
                Some(next) => SqlArg::Sql(SQL::format(" RESTART WITH %s", [SqlArg::from(next)])?),
                None => SqlArg::Sql(SQL::new("")?),
            },
        ],
    )?;
    cr.execute_sql(&statement).await
}

/// `_select_nextval(cr, seq_name)` (ir_sequence.py:52): draw the next value
/// of the PostgreSQL sequence. Python returns the `fetchone()` tuple and
/// formats it with printf; the port takes the single column as a number.
async fn _select_nextval(cr: &Cursor, seq_name: &str) -> OdooResult<i64> {
    cr.execute("SELECT nextval(%s)", &[v!(seq_name)]).await?;
    cr.fetchone()
        .await?
        .and_then(|row| row.into_iter().next())
        .and_then(|value| value.to_i64())
        .ok_or_else(|| OdooError::internal(format!("nextval({seq_name:?}) did not return a number")))
}

/// `_update_nogap(self, number_increment)` (ir_sequence.py:57): draw the next
/// value of a 'no_gap' sequence from the stored `number_next` column.
async fn _update_nogap(recs: &Records, number_increment: i64) -> OdooResult<i64> {
    recs.call("flush_recordset", &[v!(["number_next"])], &Object::new()).await?;
    let number_next = recs
        .get("number_next")
        .await?
        .to_i64()
        .ok_or_else(|| OdooError::internal("number_next of a sequence is not a number"))?;
    let id = seq_db_id(recs)?;
    let table = recs.class().table();
    recs.env()
        .cr()
        .execute(
            &format!("SELECT number_next FROM {table} WHERE id=%s FOR UPDATE NOWAIT"),
            &[v!(id)],
        )
        .await?;
    recs.env()
        .cr()
        .execute(
            &format!("UPDATE {table} SET number_next=number_next+%s WHERE id=%s "),
            &[v!(number_increment), v!(id)],
        )
        .await?;
    recs.call("invalidate_recordset", &[v!(["number_next"])], &Object::new()).await?;
    Ok(number_next)
}

/// `_predict_nextval(self, seq_id)` (ir_sequence.py:65): predict the next
/// value for the PostgreSQL sequence without consuming it.
///
/// The `server_version < 100000` fallback query of the Python source is not
/// ported: PostgreSQL 10+ is required by Odoo 20 and the port's cursor does
/// not expose the server version.
async fn _predict_nextval(recs: &Records, seq_id: &str) -> OdooResult<i64> {
    let seqname = format!("ir_sequence_{seq_id}");
    let seqtable = SQL::identifier(&seqname)?;
    let query = SQL::format(
        "SELECT last_value, \
            (SELECT increment_by FROM pg_sequences WHERE sequencename = %s), \
            is_called \
        FROM %s",
        [SqlArg::Value(Value::from(seqname.as_str())), SqlArg::Sql(seqtable)],
    )?;
    let rows = recs.env().execute_query(&query).await?;
    // [(last_value, increment_by, is_called)] = ...
    let row = rows.into_iter().next().ok_or_else(|| {
        OdooError::internal(format!("_predict_nextval({seq_id:?}): the sequence returned no row"))
    })?;
    let last_value = row
        .first()
        .and_then(Value::to_i64)
        .ok_or_else(|| OdooError::internal("_predict_nextval: last_value is not a number"))?;
    let increment_by = row
        .get(1)
        .and_then(Value::to_i64)
        .ok_or_else(|| OdooError::internal("_predict_nextval: increment_by is not a number"))?;
    let is_called = row.get(2).map(Value::is_truthy).unwrap_or(false);
    if is_called {
        Ok(last_value + increment_by)
    } else {
        // sequence has just been RESTARTed to return last_value next time
        Ok(last_value)
    }
}

/// The database id of a one-record sequence (Python `"ir_sequence_%03d" %
/// seq.id` uses `seq.id` directly); new ids have no int value, like
/// `int(NewId)` in Python.
fn seq_db_id(recs: &Records) -> OdooResult<i64> {
    let id = recs.id()?;
    id.as_i64().ok_or_else(|| {
        OdooError::internal(format!("{recs} has no database id (a new record cannot draw a number)"))
    })
}

// ---------------------------------------------------------------------------
// The pure logic of the prefix/suffix interpolation (ir_sequence.py:230-265)
// ---------------------------------------------------------------------------

/// The `sequences` mapping of `_interpolation_dict` (ir_sequence.py:241): the
/// strftime format of each interpolation key, in the Python dict order.
const SEQUENCES: &[(&str, &str)] = &[
    ("year", "%Y"),
    ("month", "%m"),
    ("day", "%d"),
    ("y", "%y"),
    ("doy", "%j"),
    ("woy", "%W"),
    ("weekday", "%w"),
    ("h24", "%H"),
    ("h12", "%I"),
    ("min", "%M"),
    ("sec", "%S"),
    ("isoyear", "%G"),
    ("isoy", "%g"),
    ("isoweek", "%V"),
];

/// `_interpolation_dict()` (ir_sequence.py:234), without the ORM: the values
/// interpolated in sequence prefixes/suffixes, built from the three dates
/// (Python: `datetime.now(self.env.tz)` for `now`, and
/// `fields.Datetime.from_string(...)` for the `ir_sequence_date` /
/// `ir_sequence_date_range` context values).
fn interpolation_dict(now: NaiveDateTime, effective_date: NaiveDateTime, range_date: NaiveDateTime) -> Object {
    let mut res = Object::new();
    for (key, format) in SEQUENCES {
        res.insert(
            (*key).to_string(),
            Value::from(effective_date.format(format).to_string()),
        );
        res.insert(
            format!("range_{key}"),
            Value::from(range_date.format(format).to_string()),
        );
        res.insert(
            format!("current_{key}"),
            Value::from(now.format(format).to_string()),
        );
    }
    res
}

/// `_interpolate(s, d)` (ir_sequence.py:231): `s % d` -- printf-style
/// interpolation of a string with a mapping. `%(key)s` looks the key up in
/// the mapping (`KeyError` when missing), `%%` is a literal `%`, and any
/// other conversion (`%u`, `%d`, ...) raises, like Python with a mapping
/// operand.
fn interpolate(s: &Value, d: &Object) -> OdooResult<String> {
    if !s.is_truthy() {
        return Ok(String::new());
    }
    let Some(s) = s.as_str() else {
        return Err(OdooError::internal(format!(
            "unsupported format string passed to {}.__mod__",
            s.type_name()
        )));
    };
    interpolate_str(s, d)
}

/// The printf-interpolation of a non-empty format string with a mapping
/// (`interpolate` on a truthy string).
fn interpolate_str(s: &str, d: &Object) -> OdooResult<String> {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => {
                return Err(OdooError::internal("incomplete format"));
            }
            Some('%') => out.push('%'),
            Some('(') => {
                // a named argument: %(name)[flags]conv
                let mut name = String::new();
                let mut closed = false;
                for nc in chars.by_ref() {
                    if nc == ')' {
                        closed = true;
                        break;
                    }
                    name.push(nc);
                }
                if !closed {
                    return Err(OdooError::internal(format!(
                        "incomplete format key in {s:?}"
                    )));
                }
                // flags then the conversion character
                let mut flags = String::new();
                let conv = loop {
                    match chars.next() {
                        None => return Err(OdooError::internal("incomplete format")),
                        Some(nc) if nc.is_ascii_alphabetic() => break nc,
                        Some(nc) => flags.push(nc),
                    }
                };
                let Some(value) = d.get(&name) else {
                    return Err(OdooError::internal(format!("KeyError: {name:?}")));
                };
                match conv {
                    's' => {
                        let _ = &flags;
                        out.push_str(&value.to_string());
                    }
                    'd' | 'i' | 'u' => {
                        let number = value
                            .to_i64()
                            .ok_or_else(|| OdooError::internal(format!("%{conv} format: a real number is required, not {}", value.type_name())))?;
                        if flags.contains('-') {
                            out.push_str(&format!("{number}"));
                        } else if let Some(rest) = flags.strip_prefix('0') {
                            let width: usize = rest.parse().unwrap_or(0);
                            out.push_str(&format!("{number:0width$}"));
                        } else if flags.is_empty() {
                            out.push_str(&format!("{number}"));
                        } else {
                            return Err(OdooError::internal(format!(
                                "unsupported format character flags {flags:?}"
                            )));
                        }
                    }
                    conv => {
                        return Err(OdooError::internal(format!(
                            "unsupported format character {conv:?}"
                        )));
                    }
                }
            }
            Some(nc) => {
                // a conversion without a mapping: Python raises
                return Err(OdooError::internal(format!(
                    "unsupported format character {nc:?}"
                )));
            }
        }
    }
    Ok(out)
}

/// The body of `_get_prefix_suffix` without the ORM (ir_sequence.py:230-261):
/// interpolate ``prefix`` and ``suffix`` with the mapping ``d``; a bad
/// format or a missing key is the Python `UserError`.
fn interpolate_prefix_suffix(prefix: &Value, suffix: &Value, name: &str, d: &Object) -> OdooResult<(String, String)> {
    match (|| Ok::<_, OdooError>((interpolate(prefix, d)?, interpolate(suffix, d)?)))() {
        Ok(pair) => Ok(pair),
        // Python catches (ValueError, TypeError, KeyError) here
        Err(_err @ OdooError::Internal(_)) => Err(OdooError::user(format!(
            "Invalid prefix or suffix for sequence \u{201c}{name}\u{201d}"
        ))),
        Err(err) => Err(err),
    }
}

/// `'%%0%sd' % self.padding % number_next` (ir_sequence.py:265): the drawn
/// number, zero-padded to the sequence's padding size.
fn padded_number(padding: i64, number_next: i64) -> String {
    let width = usize::try_from(padding.max(0)).unwrap_or(0);
    format!("{number_next:0width$}")
}

// ---------------------------------------------------------------------------
// IrSequence (ir_sequence.py:84-315)
// ---------------------------------------------------------------------------

/// `ir.sequence` (a `models.Model`): the sequence model allows to define and
/// use so-called sequence objects, used to generate unique identifiers in a
/// transaction-safe way.
pub struct IrSequence;

impl ModelDef for IrSequence {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.sequence")
            .description("Sequence")
            .order("name, id")
            .allow_sudo_commands(false) // _allow_sudo_commands
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true),
            FieldDef::char("code").string("Sequence Code"),
            FieldDef::selection(
                "implementation",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("standard".into(), "Standard".into()),
                    ("no_gap".into(), "No gap".into()),
                ]),
            )
            .string("Implementation")
            .required(true)
            .default(v!("standard"))
            .help(
                "While assigning a sequence number to a record, the 'no gap' sequence implementation ensures that \
                 each previous sequence number has been assigned already. While this sequence implementation will \
                 not skip any sequence number upon assignment, there can still be gaps in the sequence if records \
                 are deleted. The 'no gap' implementation is slower than the standard one.",
            ),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::char("prefix")
                .help("Prefix value of the record for the sequence")
                .trim(false),
            FieldDef::char("suffix")
                .help("Suffix value of the record for the sequence")
                .trim(false),
            FieldDef::integer("number_next")
                .string("Next Number")
                .required(true)
                .default(v!(1))
                .help("Next number of this sequence"),
            FieldDef::integer("number_next_actual")
                .compute("_get_number_next_actual")
                .inverse("_set_number_next_actual")
                .string("Actual Next Number")
                .help(
                    "Next number that will be used. This number can be incremented frequently so the displayed \
                     value might already be obsolete",
                ),
            FieldDef::integer("number_increment")
                .string("Step")
                .required(true)
                .default(v!(1))
                .help("The next number of the sequence will be incremented by this number"),
            FieldDef::integer("padding")
                .string("Sequence Size")
                .required(true)
                .default(v!(0))
                .help(
                    "Odoo will automatically adds some '0' on the left of the 'Next Number' to get the required \
                     padding size.",
                ),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default("_default_company_id"),
            FieldDef::boolean("use_date_range").string("Use subsequences per date_range"),
            FieldDef::one2many("date_range_ids", "ir.sequence.date_range", "sequence_id").string("Subsequences"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_company_id", _default_company_id).model(),
            Method::new("_get_number_next_actual", _get_number_next_actual),
            Method::new("_set_number_next_actual", _set_number_next_actual),
            Method::new("_get_current_sequence", _get_current_sequence).model(),
            Method::new("_onchange_prefix_suffix_ascii", _onchange_prefix_suffix_ascii)
                .onchange(&["prefix", "suffix"]),
            Method::new("create", create).create_multi(),
            Method::new("unlink", unlink),
            Method::new("write", write),
            Method::new("_next_do", _next_do),
            Method::new("_get_prefix_suffix", _get_prefix_suffix),
            Method::new("get_next_char", get_next_char),
            Method::new("_create_date_range_seq", _create_date_range_seq),
            Method::new("_next", _next),
            Method::new("next_by_id", next_by_id),
            Method::new("next_by_code", next_by_code).model(),
        ]
    }
}

method! {
    /// `_default_company_id(self)`: the `default=lambda s: s.env.company` of
    /// the `company_id` field.
    async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let company = recs.env().company().await?;
        let id = match company.id() {
            Ok(id) => id.to_value(),
            // an empty recordset reads as False in Python
            Err(_) => null,
        };
        Ok(Ret::Value(id))
    }
}

method! {
    /// `_get_number_next_actual(self)` (ir_sequence.py:97): return number
    /// from ir_sequence row when no_gap implementation, and number from
    /// postgres sequence when standard implementation.
    async fn _get_number_next_actual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for seq in recs.iter() {
            let id = seq.ids().first().cloned().unwrap_or_default();
            if !id.is_truthy() {
                seq.set("number_next_actual", 0).await?;
            } else if seq.get("implementation").await?.py_eq(&v!("standard")) {
                let seq_id = format!("{:03}", seq_db_id(&seq)?);
                seq.set("number_next_actual", _predict_nextval(recs, &seq_id).await?).await?;
            } else {
                let number_next = seq.get("number_next").await?;
                seq.set("number_next_actual", number_next).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_number_next_actual(self)` (ir_sequence.py:109).
    async fn _set_number_next_actual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for seq in recs.iter() {
            let number_next_actual = seq.get("number_next_actual").await?;
            let number_next = if number_next_actual.is_truthy() { number_next_actual } else { v!(1) };
            seq.write(vals! {"number_next": number_next}).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_current_sequence(self, sequence_date=None)` (ir_sequence.py:114):
    /// returns the object on which we can find the number_next to consider
    /// for the sequence. It could be an ir.sequence or an
    /// ir.sequence.date_range depending if use_date_range is checked or not.
    /// This function will also create the ir.sequence.date_range if none
    /// exists yet for today.
    async fn _get_current_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sequence_date: Option<Value> = p.opt("sequence_date")?;
        p.done()?;
        if !recs.get("use_date_range").await?.is_truthy() {
            return Ok(Ret::Records(recs.clone()));
        }
        let sequence_date = match sequence_date.filter(Value::is_truthy) {
            Some(date) => date,
            None => Value::from(fields_temporal::date_context_today(recs, None).await?),
        };
        let id = recs.id()?.to_value();
        let domain = Value::from_vec(vec![
            v!(["sequence_id", "=", id]),
            v!(["date_from", "<=", sequence_date.clone()]),
            v!(["date_to", ">=", sequence_date.clone()]),
        ]);
        let seq_date = recs.model("ir.sequence.date_range").search(&domain, 0, Some(1), None).await?;
        if !seq_date.is_empty() {
            return Ok(Ret::Records(seq_date));
        }
        // no date_range sequence was found, we create a new one
        let seq_date = _create_date_range_seq_impl(recs, &sequence_date).await?;
        Ok(Ret::Records(seq_date))
    }
}

method! {
    /// `_onchange_prefix_suffix_ascii(self)` (ir_sequence.py:155): warn when
    /// the prefix or suffix contains non-ASCII characters.
    async fn _onchange_prefix_suffix_ascii(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for field_name in ["prefix", "suffix"] {
            let value = recs.get(field_name).await?;
            let value = if value.is_truthy() { value.to_string() } else { String::new() };
            if !value.is_empty() && !value.is_ascii() {
                return Ok(Ret::Value(v!({"warning": v!({
                    "title": format!("Non-ASCII characters in {field_name}"),
                    "message": format!(
                        "The {field_name} {} contains non-ASCII characters. Names generated by this sequence may \
                         be printed as Code128 barcodes in reports, which only support ASCII characters.",
                        Value::from(value).py_repr(),
                    ),
                })})));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (ir_sequence.py:172): create a sequence, in
    /// implementation == standard a fast gaps-allowed PostgreSQL sequence is
    /// used.
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ret = cx.call_super(recs, args, kwargs).await?;
        let Ret::Records(seqs) = ret else {
            return Err(OdooError::internal("create() did not return a recordset"));
        };
        for seq in seqs.iter() {
            if seq.get("implementation").await?.py_eq(&v!("standard")) {
                let id = seq_db_id(&seq)?;
                let number_increment = seq.get("number_increment").await?;
                let number_increment = if number_increment.is_truthy() {
                    number_increment.to_i64().ok_or_else(|| OdooError::internal("number_increment is not a number"))?
                } else {
                    1
                };
                let number_next = seq.get("number_next").await?;
                let number_next = if number_next.is_truthy() {
                    number_next.to_i64().ok_or_else(|| OdooError::internal("number_next is not a number"))?
                } else {
                    1
                };
                _create_sequence(recs.env().cr(), &format!("ir_sequence_{id:03}"), number_increment, number_next).await?;
            }
        }
        Ok(Ret::Records(seqs))
    }
}

method! {
    /// `unlink(self)` (ir_sequence.py:181): drop the PostgreSQL sequences
    /// before removing the records.
    async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let seq_names = recs
            .iter()
            .map(|seq| Ok(format!("ir_sequence_{:03}", seq_db_id(&seq)?)))
            .collect::<OdooResult<Vec<String>>>()?;
        _drop_sequences(recs.env().cr(), &seq_names).await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `write(self, vals)` (ir_sequence.py:185): keep the PostgreSQL
    /// sequences in sync with the implementation / next number / step of the
    /// records.
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let vals = args
            .first()
            .and_then(Value::as_object)
            .ok_or_else(|| OdooError::internal("write() expects a dict of values"))?;
        let new_implementation = vals.get("implementation");
        for seq in recs.iter() {
            // 4 cases: we test the previous impl. against the new one.
            let id = seq_db_id(&seq)?;
            let i = match vals.get("number_increment") {
                Some(value) => value
                    .to_i64()
                    .ok_or_else(|| OdooError::internal("number_increment is not a number"))?,
                None => seq
                    .get("number_increment")
                    .await?
                    .to_i64()
                    .ok_or_else(|| OdooError::internal("number_increment is not a number"))?,
            };
            let n = match vals.get("number_next") {
                Some(value) => value
                    .to_i64()
                    .ok_or_else(|| OdooError::internal("number_next is not a number"))?,
                None => seq
                    .get("number_next")
                    .await?
                    .to_i64()
                    .ok_or_else(|| OdooError::internal("number_next is not a number"))?,
            };
            let unchanged = match new_implementation {
                None => true,
                Some(value) => value.py_eq(&v!("standard")),
            };
            if seq.get("implementation").await?.py_eq(&v!("standard")) {
                if unchanged {
                    // Implementation has NOT changed.
                    // Only change sequence if really requested.
                    if vals.get("number_next").map(Value::is_truthy).unwrap_or(false) {
                        _alter_sequence(recs.env().cr(), &format!("ir_sequence_{id:03}"), None, Some(n)).await?;
                    }
                    if !seq.get("number_increment").await?.py_eq(&v!(i)) {
                        _alter_sequence(recs.env().cr(), &format!("ir_sequence_{id:03}"), Some(i), None).await?;
                        seq.recs("date_range_ids")
                            .await?
                            .call("_alter_sequence", &[], &vals! {"number_increment": i})
                            .await?;
                    }
                } else {
                    // The no_gap implementation uses the stored next numbers:
                    // keep the ones of the PostgreSQL sequences being dropped.
                    let number_next = _predict_nextval(recs, &format!("{id:03}")).await?;
                    _drop_sequences(recs.env().cr(), &[format!("ir_sequence_{id:03}")]).await?;
                    if !vals.contains_key("number_next") {
                        seq.set("number_next", number_next).await?;
                    }
                    for sub_seq in seq.recs("date_range_ids").await?.iter() {
                        let sub_id = seq_db_id(&sub_seq)?;
                        let number_next = _predict_nextval(recs, &format!("{id:03}_{sub_id:03}")).await?;
                        _drop_sequences(recs.env().cr(), &[format!("ir_sequence_{id:03}_{sub_id:03}")]).await?;
                        sub_seq.set("number_next", number_next).await?;
                    }
                }
            } else {
                let unchanged = match new_implementation {
                    None => true,
                    Some(value) => value.py_eq(&v!("no_gap")),
                };
                if unchanged {
                    // pass
                } else {
                    _create_sequence(recs.env().cr(), &format!("ir_sequence_{id:03}"), i, n).await?;
                    for sub_seq in seq.recs("date_range_ids").await?.iter() {
                        let sub_id = seq_db_id(&sub_seq)?;
                        let sub_number_next = sub_seq
                            .get("number_next")
                            .await?
                            .to_i64()
                            .ok_or_else(|| OdooError::internal("number_next is not a number"))?;
                        _create_sequence(
                            recs.env().cr(),
                            &format!("ir_sequence_{id:03}_{sub_id:03}"),
                            i,
                            sub_number_next,
                        )
                        .await?;
                    }
                }
            }
        }
        cx.call_super(recs, args, kwargs).await?;
        // DLE P179
        let keys: Vec<Value> = vals.keys().map(|key| v!(key.as_str())).collect();
        recs.call("flush_model", &[Value::from_vec(keys)], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_next_do(self)` (ir_sequence.py:223): draw a number from `self`'s
    /// implementation and interpolate it.
    async fn _next_do(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!(_next_do_impl(recs).await?)))
    }
}

/// The body of `_next_do`, shared with the date-range `_next`.
async fn _next_do_impl(recs: &Records) -> OdooResult<String> {
    let number_next = if recs.get("implementation").await?.py_eq(&v!("standard")) {
        let id = seq_db_id(recs)?;
        _select_nextval(recs.env().cr(), &format!("ir_sequence_{id:03}")).await?
    } else {
        let number_increment = recs
            .get("number_increment")
            .await?
            .to_i64()
            .ok_or_else(|| OdooError::internal("number_increment is not a number"))?;
        _update_nogap(recs, number_increment).await?
    };
    get_next_char_impl(recs, number_next).await
}

/// The body of `_get_prefix_suffix` (ir_sequence.py:230): the interpolated
/// (prefix, suffix) of a singleton sequence.
async fn _get_prefix_suffix_impl(recs: &Records, date: Option<&Value>, date_range: Option<&Value>) -> OdooResult<(String, String)> {
    recs.ensure_one()?;
    // Python: now = range_date = effective_date = datetime.now(self.env.tz)
    let tz = recs.env().tz();
    let now = Utc::now().with_timezone(&tz).naive_local();
    let mut effective_date = now;
    let mut range_date = now;
    let context_date = recs.env().context().get("ir_sequence_date").filter(|v| v.is_truthy());
    if date.filter(|v| v.is_truthy()).is_some() || context_date.is_some() {
        let value = date.filter(|v| v.is_truthy()).or(context_date).expect("checked above");
        effective_date = fields_temporal::datetime_from_string(value)?
            .ok_or_else(|| OdooError::internal("invalid ir_sequence_date value"))?;
    }
    let context_range = recs
        .env()
        .context()
        .get("ir_sequence_date_range")
        .filter(|v| v.is_truthy());
    if date_range.filter(|v| v.is_truthy()).is_some() || context_range.is_some() {
        let value = date_range.filter(|v| v.is_truthy()).or(context_range).expect("checked above");
        range_date = fields_temporal::datetime_from_string(value)?
            .ok_or_else(|| OdooError::internal("invalid ir_sequence_date_range value"))?;
    }
    let d = interpolation_dict(now, effective_date, range_date);
    let name = recs.get("name").await?.to_string();
    let prefix = recs.get("prefix").await?;
    let suffix = recs.get("suffix").await?;
    interpolate_prefix_suffix(&prefix, &suffix, &name, &d)
}

method! {
    /// `_get_prefix_suffix(self, date=None, date_range=None)`
    /// (ir_sequence.py:230): the interpolated (prefix, suffix) tuple.
    async fn _get_prefix_suffix(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Option<Value> = p.opt("date")?;
        let date_range: Option<Value> = p.opt("date_range")?;
        p.done()?;
        let (prefix, suffix) = _get_prefix_suffix_impl(recs, date.as_ref(), date_range.as_ref()).await?;
        Ok(Ret::Value(Value::from((prefix, suffix))))
    }
}

/// The body of `get_next_char` (ir_sequence.py:263): the interpolated string
/// with the drawn number formatted through the padding.
async fn get_next_char_impl(recs: &Records, number_next: i64) -> OdooResult<String> {
    let (prefix, suffix) = _get_prefix_suffix_impl(recs, None, None).await?;
    let padding = recs
        .get("padding")
        .await?
        .to_i64()
        .ok_or_else(|| OdooError::internal("padding of a sequence is not a number"))?;
    Ok(format!("{}{}{}", prefix, padded_number(padding, number_next), suffix))
}

method! {
    /// `get_next_char(self, number_next)` (ir_sequence.py:263).
    async fn get_next_char(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let number_next = p.opt::<i64>("number_next")?.ok_or_else(|| {
            OdooError::internal("get_next_char() missing 1 required positional argument: 'number_next'")
        })?;
        p.done()?;
        Ok(Ret::Value(v!(get_next_char_impl(recs, number_next).await?)))
    }
}

method! {
    /// `_create_date_range_seq(self, date)` (ir_sequence.py:267): create the
    /// date-range subsequence covering ``date``.
    async fn _create_date_range_seq(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p
            .opt("date")?
            .ok_or_else(|| OdooError::internal("_create_date_range_seq() missing 1 required positional argument: 'date'"))?;
        p.done()?;
        Ok(Ret::Records(_create_date_range_seq_impl(recs, &date).await?))
    }
}

/// The date bounds of a new date range (the body of
/// `_create_date_range_seq`, without the searches): the year of ``date``,
/// clipped by the existing range above (its `date_from` becomes the upper
/// bound) and the existing range below (its `date_to` becomes the lower
/// bound).
fn date_range_bounds(date: NaiveDate, upper_date_from: Option<NaiveDate>, lower_date_to: Option<NaiveDate>) -> (NaiveDate, NaiveDate) {
    let year = date.format("%Y").to_string().parse::<i32>().expect("a 4-digit year");
    let mut date_from = NaiveDate::from_ymd_opt(year, 1, 1).expect("a valid January 1st");
    let mut date_to = NaiveDate::from_ymd_opt(year, 12, 31).expect("a valid December 31st");
    if let Some(upper_from) = upper_date_from {
        date_to = upper_from.pred_opt().expect("a decrementable date");
    }
    if let Some(lower_to) = lower_date_to {
        date_from = lower_to.succ_opt().expect("an incrementable date");
    }
    (date_from, date_to)
}

/// The body of `_create_date_range_seq` (ir_sequence.py:267).
async fn _create_date_range_seq_impl(recs: &Records, date: &Value) -> OdooResult<Records> {
    let year_date = fields_temporal::date_from_string(date)?
        .ok_or_else(|| OdooError::internal("invalid date for _create_date_range_seq"))?;
    let id = recs.id()?.to_value();
    let year_start = v!(year_date.format("%Y-01-01").to_string());
    let year_end = v!(year_date.format("%Y-12-31").to_string());

    let domain = Value::from_vec(vec![
        v!(["sequence_id", "=", id.clone()]),
        v!(["date_from", ">=", date.clone()]),
        v!(["date_from", "<=", year_start]),
    ]);
    let upper = recs
        .model("ir.sequence.date_range")
        .search(&domain, 0, Some(1), Some("date_from desc"))
        .await?;
    let upper_date_from = if upper.is_empty() {
        None
    } else {
        upper.get("date_from").await?.as_date()
    };

    let domain = Value::from_vec(vec![
        v!(["sequence_id", "=", id.clone()]),
        v!(["date_to", ">=", year_end]),
        v!(["date_to", "<=", date.clone()]),
    ]);
    let lower = recs
        .model("ir.sequence.date_range")
        .search(&domain, 0, Some(1), Some("date_to desc"))
        .await?;
    let lower_date_to = if lower.is_empty() {
        None
    } else {
        lower.get("date_to").await?.as_date()
    };

    let (date_from, date_to) = date_range_bounds(year_date, upper_date_from, lower_date_to);
    let seq_date_range = recs
        .model("ir.sequence.date_range")
        .sudo(true)
        .create(vec![vals! {
            "date_from": date_from,
            "date_to": date_to,
            "sequence_id": id,
        }])
        .await?;
    Ok(seq_date_range)
}

method! {
    /// `_next(self, sequence_date=None)` (ir_sequence.py:284): returns the
    /// next number in the preferred sequence in all the ones given in self.
    async fn _next(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sequence_date: Option<Value> = p.opt("sequence_date")?;
        p.done()?;
        if !recs.get("use_date_range").await?.is_truthy() {
            return recs.call("_next_do", &[], &Object::new()).await;
        }
        // date mode
        let dt = match sequence_date.filter(Value::is_truthy) {
            Some(date) => date,
            None => recs
                .env()
                .context()
                .get("ir_sequence_date")
                .cloned()
                .unwrap_or_else(|| Value::from(fields_temporal::datetime_now())),
        };
        let id = recs.id()?.to_value();
        let domain = Value::from_vec(vec![
            v!(["sequence_id", "=", id]),
            v!(["date_from", "<=", dt.clone()]),
            v!(["date_to", ">=", dt.clone()]),
        ]);
        let mut seq_date = recs.model("ir.sequence.date_range").search(&domain, 0, Some(1), None).await?;
        if seq_date.is_empty() {
            seq_date = _create_date_range_seq_impl(recs, &dt).await?;
        }
        // Python: ir_sequence_date = dt.replace(tzinfo=None) if
        // isinstance(dt, datetime) else dt -- the port's datetimes are naive
        // already, so `dt` is passed as is.
        let ir_sequence_date = dt;
        let date_from = seq_date.get("date_from").await?;
        let next = seq_date
            .with_context(vals! {
                "ir_sequence_date_range": date_from,
                "ir_sequence_date": ir_sequence_date,
            })
            .call("_next", &[], &Object::new())
            .await?;
        Ok(next)
    }
}

method! {
    /// `next_by_id(self, sequence_date=None)` (ir_sequence.py:296): draw an
    /// interpolated string using the specified sequence.
    async fn next_by_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sequence_date: Option<Value> = p.opt("sequence_date")?;
        p.done()?;
        recs.browse(()).check_access("read").await?;
        let mut next_kwargs = Object::new();
        if let Some(date) = &sequence_date {
            next_kwargs.insert("sequence_date".into(), date.clone());
        }
        recs.call("_next", &[], &next_kwargs).await
    }
}

method! {
    /// `next_by_code(self, sequence_code, sequence_date=None)`
    /// (ir_sequence.py:302): draw an interpolated string using a sequence
    /// with the requested code. If several sequences with the correct code
    /// are available to the user (multi-company cases), the one from the
    /// user's current company will be used.
    async fn next_by_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sequence_code: String = p.opt("sequence_code")?.ok_or_else(|| {
            OdooError::internal("next_by_code() missing 1 required positional argument: 'sequence_code'")
        })?;
        let sequence_date: Option<Value> = p.opt("sequence_date")?;
        p.done()?;
        recs.browse(()).check_access("read").await?;
        let company_id = recs.env().company().await?.id()?.to_value();
        let domain = Value::from_vec(vec![
            v!(["code", "=", sequence_code.clone()]),
            v!(["company_id", "in", v!([company_id, false])]),
        ]);
        let seq_ids = recs.search(&domain, 0, None, Some("company_id")).await?;
        if seq_ids.is_empty() {
            log::debug!(
                target: "odoo.addons.base.models.ir_sequence",
                "No ir.sequence has been found for code '{}'. Please make sure a sequence is set for current company.",
                sequence_code,
            );
            return Ok(Ret::Value(v!(false)));
        }
        let seq_id = seq_ids.slice(0, Some(1));
        let mut next_kwargs = Object::new();
        if let Some(date) = &sequence_date {
            next_kwargs.insert("sequence_date".into(), date.clone());
        }
        seq_id.call("_next", &[], &next_kwargs).await
    }
}

// ---------------------------------------------------------------------------
// IrSequenceDate_Range (ir_sequence.py:318-401)
// ---------------------------------------------------------------------------

/// `ir.sequence.date_range` (a `models.Model`): a subsequence of
/// `ir.sequence` covering a date range. The struct keeps the Python class
/// name (`IrSequenceDate_Range`).
#[allow(non_camel_case_types)]
pub struct IrSequenceDate_Range;

impl ModelDef for IrSequenceDate_Range {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.sequence.date_range")
            .description("Sequence Date Range")
            .rec_name("sequence_id")
            .allow_sudo_commands(false) // _allow_sudo_commands
            .sql_constraint(SqlConstraint::new(
                "unique_range_per_sequence",
                "UNIQUE(sequence_id, date_from, date_to)",
                "You cannot create two date ranges for the same sequence with the same date range.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::date("date_from").string("From").required(true),
            FieldDef::date("date_to").string("To").required(true),
            FieldDef::many2one("sequence_id", "ir.sequence")
                .string("Main Sequence")
                .required(true)
                .ondelete("cascade"),
            FieldDef::integer("number_next")
                .string("Next Number")
                .required(true)
                .default(v!(1))
                .help("Next number of this sequence"),
            FieldDef::integer("number_next_actual")
                .compute("_get_number_next_actual")
                .inverse("_set_number_next_actual")
                .string("Actual Next Number")
                .help(
                    "Next number that will be used. This number can be incremented frequently so the displayed \
                     value might already be obsolete",
                ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_number_next_actual", dr_get_number_next_actual),
            Method::new("_set_number_next_actual", dr_set_number_next_actual),
            Method::new("default_get", dr_default_get).model(),
            Method::new("_next", dr_next),
            Method::new("_alter_sequence", dr_alter_sequence),
            Method::new("create", dr_create).create_multi(),
            Method::new("unlink", dr_unlink),
            Method::new("write", dr_write),
        ]
    }
}

method! {
    /// `_get_number_next_actual(self)` (ir_sequence.py:329): return number
    /// from ir_sequence row when no_gap implementation, and number from
    /// postgres sequence when standard implementation.
    async fn dr_get_number_next_actual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for seq in recs.iter() {
            let id = seq.ids().first().cloned().unwrap_or_default();
            if !id.is_truthy() {
                seq.set("number_next_actual", 0).await?;
            } else if seq.recs("sequence_id").await?.get("implementation").await?.py_eq(&v!("standard")) {
                let main_id = seq_db_id(&seq.recs("sequence_id").await?)?;
                let seq_id = format!("{main_id:03}_{:03}", seq_db_id(&seq)?);
                seq.set("number_next_actual", _predict_nextval(recs, &seq_id).await?).await?;
            } else {
                let number_next = seq.get("number_next").await?;
                seq.set("number_next_actual", number_next).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_number_next_actual(self)` (ir_sequence.py:341).
    async fn dr_set_number_next_actual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for seq in recs.iter() {
            let number_next_actual = seq.get("number_next_actual").await?;
            let number_next = if number_next_actual.is_truthy() { number_next_actual } else { v!(1) };
            seq.write(vals! {"number_next": number_next}).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `default_get(self, fields)` (ir_sequence.py:346): a new date range
    /// starts its actual next number at 1.
    async fn dr_default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ret = cx.call_super(recs, args, kwargs).await?;
        let Ret::Value(result) = ret else {
            return Err(OdooError::internal("default_get() did not return a dict"));
        };
        let mut result = result
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("default_get() did not return a dict"))?;
        let fields = args.first().cloned().unwrap_or(Value::Array(Vec::new()));
        if fields
            .as_slice()
            .is_some_and(|items| items.iter().any(|item| item.py_eq(&v!("number_next_actual"))))
        {
            result.insert("number_next_actual".into(), v!(1));
        }
        Ok(Ret::Value(result.into()))
    }
}

method! {
    /// `_next(self)` (ir_sequence.py:361): draw a number from the date range.
    async fn dr_next(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let sequence_id = recs.recs("sequence_id").await?;
        let number_next = if sequence_id.get("implementation").await?.py_eq(&v!("standard")) {
            let main_id = seq_db_id(&sequence_id)?;
            let id = seq_db_id(recs)?;
            _select_nextval(recs.env().cr(), &format!("ir_sequence_{main_id:03}_{id:03}")).await?
        } else {
            let number_increment = sequence_id
                .get("number_increment")
                .await?
                .to_i64()
                .ok_or_else(|| OdooError::internal("number_increment is not a number"))?;
            _update_nogap(recs, number_increment).await?
        };
        sequence_id.call("get_next_char", &[v!(number_next)], &Object::new()).await
    }
}

method! {
    /// `_alter_sequence(self, number_increment=None, number_next=None)`
    /// (ir_sequence.py:368).
    async fn dr_alter_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let number_increment: Option<i64> = p.opt("number_increment")?;
        let number_next: Option<i64> = p.opt("number_next")?;
        p.done()?;
        for seq in recs.iter() {
            let main_id = seq_db_id(&seq.recs("sequence_id").await?)?;
            let id = seq_db_id(&seq)?;
            _alter_sequence(
                recs.env().cr(),
                &format!("ir_sequence_{main_id:03}_{id:03}"),
                number_increment,
                number_next,
            )
            .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (ir_sequence.py:373): create a sequence, in
    /// implementation == standard a fast gaps-allowed PostgreSQL sequence is
    /// used.
    async fn dr_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ret = cx.call_super(recs, args, kwargs).await?;
        let Ret::Records(seqs) = ret else {
            return Err(OdooError::internal("create() did not return a recordset"));
        };
        for seq in seqs.iter() {
            let main_seq = seq.recs("sequence_id").await?;
            if main_seq.get("implementation").await?.py_eq(&v!("standard")) {
                let main_id = seq_db_id(&main_seq)?;
                let id = seq_db_id(&seq)?;
                let number_increment = main_seq
                    .get("number_increment")
                    .await?
                    .to_i64()
                    .ok_or_else(|| OdooError::internal("number_increment is not a number"))?;
                let number_next_actual = seq.get("number_next_actual").await?;
                let number_next = if number_next_actual.is_truthy() {
                    number_next_actual
                        .to_i64()
                        .ok_or_else(|| OdooError::internal("number_next_actual is not a number"))?
                } else {
                    1
                };
                _create_sequence(
                    recs.env().cr(),
                    &format!("ir_sequence_{main_id:03}_{id:03}"),
                    number_increment,
                    number_next,
                )
                .await?;
            }
        }
        Ok(Ret::Records(seqs))
    }
}

method! {
    /// `unlink(self)` (ir_sequence.py:383): drop the PostgreSQL sequences
    /// before removing the records.
    async fn dr_unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut seq_names = Vec::with_capacity(recs.len());
        for seq in recs.iter() {
            let main_id = seq_db_id(&seq.recs("sequence_id").await?)?;
            seq_names.push(format!("ir_sequence_{main_id:03}_{:03}", seq_db_id(&seq)?));
        }
        _drop_sequences(recs.env().cr(), &seq_names).await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `write(self, vals)` (ir_sequence.py:387): alter the PostgreSQL
    /// sequence when the next number changes.
    ///
    /// DLE P179: `test_in_invoice_line_onchange_sequence_number_1` --
    /// _update_nogap does a select to get the next sequence number_next. When
    /// changing (writing) the number next of a sequence, the number next
    /// must be flushed before doing the select.
    async fn dr_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let vals = args
            .first()
            .and_then(Value::as_object)
            .ok_or_else(|| OdooError::internal("write() expects a dict of values"))?;
        if vals.get("number_next").map(Value::is_truthy).unwrap_or(false) {
            let number_next = vals
                .get("number_next")
                .and_then(Value::to_i64)
                .ok_or_else(|| OdooError::internal("number_next is not a number"))?;
            let seq_to_alter = recs
                .filtered(|seq| {
                    Box::pin(async move {
                        Ok(seq.recs("sequence_id").await?.get("implementation").await?.py_eq(&v!("standard")))
                    })
                })
                .await?;
            seq_to_alter
                .call("_alter_sequence", &[], &vals! {"number_next": number_next})
                .await?;
        }
        cx.call_super(recs, args, kwargs).await?;
        let keys: Vec<Value> = vals.keys().map(|key| v!(key.as_str())).collect();
        recs.call("flush_model", &[Value::from_vec(keys)], &Object::new()).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests (the pure logic; the expected values come from
// base/tests/test_ir_sequence.py and from the Python source)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The interpolation dict of a fixed date (`test_ir_sequence_iso_directives`
    /// and `test_ir_sequence_interpolation_dict` exercise the same formats).
    #[test]
    fn test_interpolation_dict() {
        let now = NaiveDate::from_ymd_opt(2024, 1, 15)
            .unwrap()
            .and_hms_opt(10, 2, 3)
            .unwrap();
        let effective = NaiveDate::from_ymd_opt(2025, 3, 7)
            .unwrap()
            .and_hms_opt(14, 30, 5)
            .unwrap();
        let range = NaiveDate::from_ymd_opt(2023, 12, 31)
            .unwrap()
            .and_hms_opt(23, 59, 59)
            .unwrap();
        let d = interpolation_dict(now, effective, range);
        // effective_date values
        assert_eq!(d.get("year").and_then(Value::as_str), Some("2025"));
        assert_eq!(d.get("month").and_then(Value::as_str), Some("03"));
        assert_eq!(d.get("day").and_then(Value::as_str), Some("07"));
        assert_eq!(d.get("y").and_then(Value::as_str), Some("25"));
        assert_eq!(d.get("doy").and_then(Value::as_str), Some("066"));
        assert_eq!(d.get("woy").and_then(Value::as_str), Some("09"));
        assert_eq!(d.get("weekday").and_then(Value::as_str), Some("5"));
        assert_eq!(d.get("h24").and_then(Value::as_str), Some("14"));
        assert_eq!(d.get("h12").and_then(Value::as_str), Some("02"));
        assert_eq!(d.get("min").and_then(Value::as_str), Some("30"));
        assert_eq!(d.get("sec").and_then(Value::as_str), Some("05"));
        // 2025-03-07 is ISO week 10, ISO year 2025
        assert_eq!(d.get("isoyear").and_then(Value::as_str), Some("2025"));
        assert_eq!(d.get("isoy").and_then(Value::as_str), Some("25"));
        assert_eq!(d.get("isoweek").and_then(Value::as_str), Some("10"));
        // range_date values
        assert_eq!(d.get("range_year").and_then(Value::as_str), Some("2023"));
        assert_eq!(d.get("range_month").and_then(Value::as_str), Some("12"));
        assert_eq!(d.get("range_day").and_then(Value::as_str), Some("31"));
        // now values
        assert_eq!(d.get("current_year").and_then(Value::as_str), Some("2024"));
        assert_eq!(d.get("current_h24").and_then(Value::as_str), Some("10"));
        assert_eq!(d.get("current_sec").and_then(Value::as_str), Some("03"));
        // every key of `sequences` produces the three forms
        for (key, _) in SEQUENCES {
            assert!(d.contains_key(*key), "{key}");
            assert!(d.contains_key(&format!("range_{key}")), "range_{key}");
            assert!(d.contains_key(&format!("current_{key}")), "current_{key}");
        }
    }

    /// `interpolate` with a mapping: named arguments, literal `%%`, empty
    /// string, and the Python errors (unsupported format character, missing
    /// key, incomplete format).
    #[test]
    fn test_interpolate() {
        let d = vals! {"year": "2024", "month": "03", "number": 42i64};
        assert_eq!(interpolate(&v!(""), &d).unwrap(), "");
        assert_eq!(interpolate(&null, &d).unwrap(), "");
        assert_eq!(interpolate(&v!("plain"), &d).unwrap(), "plain");
        assert_eq!(interpolate(&v!("%(year)s/%(month)s/"), &d).unwrap(), "2024/03/");
        assert_eq!(interpolate(&v!("100%%"), &d).unwrap(), "100%");
        assert_eq!(interpolate(&v!("%(number)05d"), &d).unwrap(), "00042");
        assert_eq!(interpolate(&v!("%(number)d"), &d).unwrap(), "42");
        // missing key: KeyError
        let err = interpolate(&v!("%(invalid)s"), &d).unwrap_err();
        assert!(err.to_string().contains("KeyError"), "{err}");
        // unsupported format character: ValueError
        let err = interpolate(&v!("%u"), &d).unwrap_err();
        assert!(err.to_string().contains("unsupported format character"), "{err}");
        // incomplete format: ValueError
        assert!(interpolate(&v!("100%"), &d).is_err());
        assert!(interpolate(&v!("%(year"), &d).is_err());
        // no trailing conversion char
        assert!(interpolate(&v!("%(year)"), &d).is_err());
    }

    /// `_get_prefix_suffix` maps the interpolation failures to the
    /// `UserError` of the Python source (`test_ir_sequence_prefix`,
    /// `test_ir_sequence_suffix`).
    #[test]
    fn test_interpolate_prefix_suffix_user_error() {
        let d = interpolation_dict(
            NaiveDate::from_ymd_opt(2024, 1, 15).unwrap().and_hms_opt(0, 0, 0).unwrap(),
            NaiveDate::from_ymd_opt(2024, 1, 15).unwrap().and_hms_opt(0, 0, 0).unwrap(),
            NaiveDate::from_ymd_opt(2024, 1, 15).unwrap().and_hms_opt(0, 0, 0).unwrap(),
        );
        // invalid prefix '%u'
        let err = interpolate_prefix_suffix(&v!("%u"), &v!(""), "Test sequence", &d).unwrap_err();
        assert!(err.is_user_error(), "{err}");
        assert_eq!(
            err.to_string(),
            "Invalid prefix or suffix for sequence \u{201c}Test sequence\u{201d}"
        );
        // invalid suffix '%(invalid)s'
        let err = interpolate_prefix_suffix(&v!(""), &v!("/%(invalid)s"), "Test sequence", &d).unwrap_err();
        assert!(err.is_user_error(), "{err}");
        assert!(err.to_string().contains("Invalid prefix or suffix"), "{err}");
        // a valid pair interpolates
        let (prefix, suffix) = interpolate_prefix_suffix(&v!("%(year)s/%(month)s/"), &v!("/%(day)s"), "S", &d).unwrap();
        assert_eq!((prefix.as_str(), suffix.as_str()), ("2024/01/", "/15"));
    }

    /// `get_next_char` formats the drawn number through the padding:
    /// `TestIrSequenceInit.test_00_read_next_sequence` reads "0004" with
    /// `padding: 4`, and `test_ir_sequence_create` draws "1" with the default
    /// padding 0.
    #[test]
    fn test_padded_number() {
        assert_eq!(padded_number(4, 4), "0004");
        assert_eq!(padded_number(4, 1), "0001");
        assert_eq!(padded_number(0, 1), "1");
        assert_eq!(padded_number(0, 42), "42");
        assert_eq!(padded_number(3, 15), "015");
        // padding beyond the number width is a no-op
        assert_eq!(padded_number(2, 1234), "1234");
    }

    /// The PostgreSQL sequence names (`"ir_sequence_%03d" % seq.id` and
    /// `"ir_sequence_%03d_%03d" % (main.id, seq.id)`).
    #[test]
    fn test_sequence_names() {
        let id = 42;
        assert_eq!(format!("ir_sequence_{id:03}"), "ir_sequence_042");
        let (main_id, sub_id) = (7, 312);
        assert_eq!(format!("ir_sequence_{main_id:03}_{sub_id:03}"), "ir_sequence_007_312");
        // a one-digit id is zero-padded like Python's %03d
        let one = 1;
        assert_eq!(format!("ir_sequence_{one:03}"), "ir_sequence_001");
    }

    /// The date bounds of `_create_date_range_seq` (`date_range_bounds`):
    /// `TestIrSequenceDateRangeStandard.test_ir_sequence_date_range_1_create`
    /// expects the new range to stop at January 17 after an upper range was
    /// moved to January 18, and the plain year bounds otherwise.
    #[test]
    fn test_date_range_bounds() {
        let date = NaiveDate::from_ymd_opt(2023, 1, 16).unwrap();
        // no existing range: the whole year
        let (from, to) = date_range_bounds(date, None, None);
        assert_eq!((from, to), (NaiveDate::from_ymd_opt(2023, 1, 1).unwrap(), NaiveDate::from_ymd_opt(2023, 12, 31).unwrap()));
        // an existing range starting January 18 clips date_to to January 17
        let upper_from = NaiveDate::from_ymd_opt(2023, 1, 18).unwrap();
        let (from, to) = date_range_bounds(date, Some(upper_from), None);
        assert_eq!((from, to), (NaiveDate::from_ymd_opt(2023, 1, 1).unwrap(), NaiveDate::from_ymd_opt(2023, 1, 17).unwrap()));
        // an existing range ending January 10 starts the new one at January 11
        let lower_to = NaiveDate::from_ymd_opt(2023, 1, 10).unwrap();
        let (from, to) = date_range_bounds(date, None, Some(lower_to));
        assert_eq!((from, to), (NaiveDate::from_ymd_opt(2023, 1, 11).unwrap(), NaiveDate::from_ymd_opt(2023, 12, 31).unwrap()));
        // both branches apply, and the bounds follow the year of `date`
        let (from, to) = date_range_bounds(date, Some(upper_from), Some(lower_to));
        assert_eq!((from, to), (NaiveDate::from_ymd_opt(2023, 1, 11).unwrap(), NaiveDate::from_ymd_opt(2023, 1, 17).unwrap()));
        let date_2025 = NaiveDate::from_ymd_opt(2025, 6, 15).unwrap();
        let (from, to) = date_range_bounds(date_2025, None, None);
        assert_eq!((from, to), (NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(), NaiveDate::from_ymd_opt(2025, 12, 31).unwrap()));
    }
}
