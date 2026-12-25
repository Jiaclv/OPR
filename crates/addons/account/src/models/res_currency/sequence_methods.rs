//! The method bodies of `SequenceMixin`
//! (`odoo/addons/account/models/sequence_mixin.py`, unit
//! account-mdl-res_currency), registered by [`super::sequence_mixin`].
//!
//! The pure regex/format helpers live in [`super::sequence_regex`]; this
//! module wires them to the model: the class attributes are read through the
//! dynamic dispatch (`_sequence_field`, `_sequence_date_field`,
//! `_sequence_index`, the five `_sequence_*_regex`), so a subclass override
//! takes precedence like a Python class attribute does.

use chrono::{Datelike, NaiveDate};

use odoo::prelude::*;

use odoo_orm::fields::{field_key, FieldKey};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;
use odoo_orm::records::Records;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::sequence_regex::{
    self, SequencePattern, deduce_sequence_number_reset as deduce_pure, format_sequence,
    get_sequence_format_param as format_param_pure, is_builtin, split_sequence, validate_fiscalyear_difference,
};
use super::shared::{
    cr_cache_object, db_id, ids_of_value, origin_id_of, registry_model, ret_value, to_date,
};

/// The `sequence.mixin` cache key of `cr.cache` (sequence_mixin.py:113).
pub(crate) const SEQUENCE_CACHE_KEY: &str = "sequence.mixin";

/// The value of a class attribute read through the dispatch (the port's
/// stand-in for `self._sequence_field` and friends).
async fn attr_value(recs: &Records, name: &str) -> OdooResult<Value> {
    match recs.call(name, &[], &Object::new()).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{name} did not return a value"))),
    }
}

/// The value of a class attribute as a string.
async fn attr_string(recs: &Records, name: &str) -> OdooResult<String> {
    Ok(attr_value(recs, name).await?.to_string())
}

/// The five `_sequence_*_regex` strings of the model, resolved through the
/// dispatch.
async fn pattern_strings(recs: &Records) -> OdooResult<[String; 5]> {
    Ok([
        attr_string(recs, "_sequence_year_range_monthly_regex").await?,
        attr_string(recs, "_sequence_year_range_regex").await?,
        attr_string(recs, "_sequence_monthly_regex").await?,
        attr_string(recs, "_sequence_yearly_regex").await?,
        attr_string(recs, "_sequence_fixed_regex").await?,
    ])
}

/// Whether every regex the model carries is one of the built-in patterns the
/// port's matcher implements.
fn all_builtin(strings: &[String; 5]) -> bool {
    let patterns = [
        SequencePattern::YearRangeMonthly,
        SequencePattern::YearRange,
        SequencePattern::Monthly,
        SequencePattern::Yearly,
        SequencePattern::Fixed,
    ];
    strings.iter().zip(patterns).all(|(regex, pattern)| is_builtin(pattern, regex))
}

/// The `todo!` for a custom/override sequence regex: the Python tree reaches
/// it through `journal_id.sequence_override_regex` (account_move.py:93-111)
/// and the override patterns may use lookarounds, which the `regex` crate
/// does not support.
const OVERRIDE_REGEX_TODO: &str =
    "a custom/override _sequence_*_regex (e.g. journal_id.sequence_override_regex, \
     account_move.py:93-111) needs a regex engine with lookarounds (fancy-regex)";

/// `deduce_sequence_number_reset` resolving the model's regexes first.
async fn deduce_resolved(recs: &Records, name: &str) -> OdooResult<&'static str> {
    let strings = pattern_strings(recs).await?;
    if !all_builtin(&strings) {
        todo!("TODO(port): sequence_mixin.py:201 {OVERRIDE_REGEX_TODO}")
    }
    let (reset, _pattern, _dict) = deduce_pure(name)?;
    Ok(reset)
}

/// `_get_sequence_format_param` resolving the model's regexes first.
async fn format_param_resolved(recs: &Records, previous: &str) -> OdooResult<sequence_regex::FormatParam> {
    let strings = pattern_strings(recs).await?;
    if !all_builtin(&strings) {
        todo!("TODO(port): sequence_mixin.py:335 {OVERRIDE_REGEX_TODO}")
    }
    format_param_pure(previous)
}

/// The `_get_sequence_date_range` tuple read back from a dynamic call: two
/// dates and the optional forced years (the Python `None`s).
fn parse_range_tuple(value: &Value) -> OdooResult<(NaiveDate, NaiveDate, Option<i32>, Option<i32>)> {
    let Some(parts) = value.as_slice() else {
        return Err(OdooError::internal("_get_sequence_date_range did not return a 4-tuple"));
    };
    if parts.len() != 4 {
        return Err(OdooError::internal("_get_sequence_date_range did not return a 4-tuple"));
    }
    let date_start = to_date(&parts[0])
        .ok_or_else(|| OdooError::internal("_get_sequence_date_range returned a non-date start"))?;
    let date_end = to_date(&parts[1])
        .ok_or_else(|| OdooError::internal("_get_sequence_date_range returned a non-date end"))?;
    let forced_year_start = parts[2].as_i64().map(|year| year as i32);
    let forced_year_end = parts[3].as_i64().map(|year| year as i32);
    Ok((date_start, date_end, forced_year_start, forced_year_end))
}

/// `format_date(self.env, date)` (tools/misc.py): the date in the
/// environment language's date format, English as the fallback.
async fn format_date_value(recs: &Records, date: NaiveDate) -> OdooResult<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(code) = recs.env().lang().await? {
        candidates.push(code);
    }
    candidates.push("en_US".to_string());
    let mut lang = odoo_tools::misc::lang::LangInfo::default_en_us();
    for code in candidates {
        let data = match recs
            .model("res.lang")
            .call("_get_data", &[], &vals! {"code": code.clone()})
            .await
        {
            Ok(ret) => ret_value(ret, "res.lang._get_data")?,
            Err(_) => continue,
        };
        let Some(object) = data.as_object() else { continue };
        let Some(code) = object.get("code").and_then(Value::as_str) else { continue };
        let field = |key: &str| object.get(key).map(Value::to_string).unwrap_or_default();
        lang = odoo_tools::misc::lang::LangInfo {
            id: object.get("id").and_then(Value::as_i64).unwrap_or(0),
            code: code.to_string(),
            date_format: field("date_format"),
            time_format: field("time_format"),
            decimal_point: field("decimal_point"),
            thousands_sep: field("thousands_sep"),
            grouping: field("grouping"),
        };
        break;
    }
    odoo_tools::misc::lang::format_date(&Value::Date(date), &lang, None)
}

// The class attributes of the mixin, registered as methods so a subclass
// override takes precedence through the dynamic dispatch (see the module
// docs of `sequence_mixin.rs`).

method! {
    /// `_sequence_field` (sequence_mixin.py:28): the field holding the
    /// sequence — `self._sequence_field` in Python.
    pub async fn _sequence_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!("name")))
    }
}

method! {
    /// `_sequence_date_field` (sequence_mixin.py:29): the field holding the
    /// date the sequence matches — `self._sequence_date_field`.
    pub async fn _sequence_date_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!("date")))
    }
}

method! {
    /// `_sequence_index` (sequence_mixin.py:30): the field the sequence is
    /// indexed with, `False` (None) on the mixin itself.
    pub async fn _sequence_index(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_sequence_year_range_monthly_regex` (sequence_mixin.py:42): the
    /// `f'-string` built from the module constants.
    pub async fn _sequence_year_range_monthly_regex(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(sequence_regex::builtin_regex(SequencePattern::YearRangeMonthly))))
    }
}

method! {
    /// `_sequence_year_range_regex` (sequence_mixin.py:43).
    pub async fn _sequence_year_range_regex(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(sequence_regex::builtin_regex(SequencePattern::YearRange))))
    }
}

method! {
    /// `_sequence_monthly_regex` (sequence_mixin.py:44).
    pub async fn _sequence_monthly_regex(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(sequence_regex::builtin_regex(SequencePattern::Monthly))))
    }
}

method! {
    /// `_sequence_yearly_regex` (sequence_mixin.py:45).
    pub async fn _sequence_yearly_regex(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(sequence_regex::builtin_regex(SequencePattern::Yearly))))
    }
}

method! {
    /// `_sequence_fixed_regex` (sequence_mixin.py:46).
    pub async fn _sequence_fixed_regex(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(sequence_regex::builtin_regex(SequencePattern::Fixed))))
    }
}

method! {
    /// `init(self)` (sequence_mixin.py:51): add the indexes optimising the
    /// query searching for the highest sequence number, and warn when the
    /// unique index of the sequence field is missing.
    pub async fn init(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `if not self._abstract and self._sequence_index:`
        let abstract_ = recs.class().is_abstract();
        let sequence_index = attr_value(recs, "_sequence_index").await?;
        if !abstract_ && sequence_index.is_truthy() {
            let table = recs.class().table();
            let index_name = format!("{table}_sequence_index");
            if !odoo_tools::sql::index_exists(recs.env().cr(), &index_name).await? {
                let sequence_field = attr_string(recs, "_sequence_field").await?;
                let sql = SQL::format(
                    concat!(
                        "CREATE INDEX %s ON %s (%s, sequence_prefix desc, sequence_number desc, %s);\n",
                        "CREATE INDEX %s ON %s (%s, id desc, sequence_prefix);",
                    ),
                    [
                        SqlArg::Sql(SQL::identifier(&index_name)?),
                        SqlArg::Sql(SQL::identifier(&table)?),
                        SqlArg::Sql(SQL::identifier(&sequence_index.to_string())?),
                        SqlArg::Sql(SQL::identifier(&sequence_field)?),
                        SqlArg::Sql(SQL::identifier(&format!("{index_name}2"))?),
                        SqlArg::Sql(SQL::identifier(&table)?),
                        SqlArg::Sql(SQL::identifier(&sequence_index.to_string())?),
                    ],
                )?;
                recs.env().cr().execute_sql(&sql).await?;
            }
            let unique_index = SQL::format(
                concat!(
                    "SELECT 1\n",
                    "  FROM pg_class t\n",
                    "  JOIN pg_index ix ON t.oid = ix.indrelid\n",
                    "  JOIN pg_attribute a ON a.attrelid = t.oid\n",
                    "                                     AND a.attnum = ANY(ix.indkey)\n",
                    " WHERE t.relkind = 'r'\n",
                    "   AND t.relname = %s\n",
                    "   AND t.relnamespace = current_schema::regnamespace\n",
                    "   AND a.attname = %s\n",
                    "   AND ix.indisunique",
                ),
                [
                    SqlArg::Value(Value::from(recs.class().table())),
                    SqlArg::Value(Value::from(attr_string(recs, "_sequence_field").await?)),
                ],
            )?;
            let rows = recs.env().execute_query(&unique_index).await?;
            if rows.is_empty() {
                // `_logger.warning(...)` (sequence_mixin.py:83)
                odoo::netsvc::Logger::new("odoo.addons.account.models.sequence_mixin").warning(format!(
                    "A unique index for `sequence.mixin` is missing on {}. This will cause duplicated sequences under heavy load.",
                    recs.class().table(),
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_sequence_cache(self)` (sequence_mixin.py:89): the transaction
    /// cache of the sequence values (`cr.cache['sequence.mixin']`). The port
    /// returns a snapshot of the dict — the mutating caller is
    /// `_locked_increment`, which reaches the live map directly.
    pub async fn _get_sequence_cache(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let snapshot = cr_cache_object(recs.env().cr(), SEQUENCE_CACHE_KEY, |_object| Ok(Value::Bool(true)))?;
        let cache = recs.env().cr().cache.lock().unwrap_or_else(|p| p.into_inner());
        let value = cache.get(SEQUENCE_CACHE_KEY).cloned().unwrap_or_else(Value::object);
        let _ = snapshot;
        Ok(Ret::Value(value))
    }
}

method! {
    /// `write(self, vals)` (sequence_mixin.py:115): clear the sequence cache
    /// when the sequence field is written (unless the caller is
    /// `_set_next_sequence`, which passes `clear_sequence_mixin_cache=False`).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let sequence_field = attr_string(recs, "_sequence_field").await?;
        let clear = recs
            .env()
            .context()
            .get("clear_sequence_mixin_cache")
            .map_or(true, Value::is_truthy);
        if vals.contains_key(&sequence_field) && clear {
            cr_cache_object(recs.env().cr(), SEQUENCE_CACHE_KEY, |object| {
                object.clear();
                Ok(Value::Bool(true))
            })?;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_sequence_date_range(self, reset)` (sequence_mixin.py:120): the
    /// `[start, end]` dates the sequence covers for the given reset, plus the
    /// forced years of an override (the Python `None`s).
    pub async fn _get_sequence_date_range(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let reset: String = p.get("reset", String::new())?;
        p.done()?;
        let (start, end) = sequence_date_range_mixin_impl(recs, &reset).await?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from(start),
            Value::from(end),
            Value::Null,
            Value::Null,
        ])))
    }
}

/// The body of `sequence.mixin._get_sequence_date_range(reset)`
/// (sequence_mixin.py:120) — shared with the overrides that fall back on the
/// mixin (`super()._get_sequence_date_range(reset)`).
pub(crate) async fn sequence_date_range_mixin_impl(
    recs: &Records,
    reset: &str,
) -> OdooResult<(NaiveDate, NaiveDate)> {
    let date_field = attr_string(recs, "_sequence_date_field").await?;
    let Some(ref_date) = to_date(&recs.get(&date_field).await?) else {
        return Err(OdooError::internal(format!(
            "_get_sequence_date_range: the {date_field} of the record is not a date"
        )));
    };
    Ok(match reset {
        "year" | "year_range" | "year_range_month" => (
            NaiveDate::from_ymd_opt(ref_date.year(), 1, 1).expect("January 1st is a date"),
            NaiveDate::from_ymd_opt(ref_date.year(), 12, 31).expect("December 31st is a date"),
        ),
        "month" => odoo_tools::date_utils::get_month(ref_date)?,
        "never" => (
            NaiveDate::from_ymd_opt(1, 1, 1).expect("year 1 is a valid date"),
            NaiveDate::from_ymd_opt(9999, 12, 31).expect("December 31st is a date"),
        ),
        other => {
            // Python: `raise NotImplementedError(reset)`
            return Err(OdooError::internal(format!("NotImplementedError: {other}")));
        }
    })
}

method! {
    /// `_must_check_constrains_date_sequence(self)` (sequence_mixin.py:130).
    pub async fn _must_check_constrains_date_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Bool(true)))
    }
}

method! {
    /// `_year_match(self, format_value, year)` (sequence_mixin.py:133): the
    /// truncated year equals the format value.
    pub async fn _year_match(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let format_value: i64 = p.get("format_value", 0)?;
        let year: i64 = p.get("year", 0)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Bool(sequence_regex::year_match(format_value, year))))
    }
}

method! {
    /// `_truncate_year_to_length(self, year, length)` (sequence_mixin.py:136).
    pub async fn _truncate_year_to_length(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let year: i64 = p.get("year", 0)?;
        let length: i64 = p.get("length", 0)?;
        p.done()?;
        let _ = recs;
        if length < 0 {
            return Err(OdooError::internal("_truncate_year_to_length: negative length"));
        }
        Ok(Ret::Value(Value::Int(sequence_regex::truncate_year_to_length(year, length as usize))))
    }
}

method! {
    /// `_sequence_matches_date(self)` (sequence_mixin.py:139): whether the
    /// sequence number of the record is aligned with its date (the years and
    /// month the sequence format carries are the ones of the date).
    pub async fn _sequence_matches_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let date_field = attr_string(recs, "_sequence_date_field").await?;
        let Some(date) = to_date(&recs.get(&date_field).await?) else {
            return Ok(Ret::Value(Value::Bool(true)));
        };
        let sequence_field = attr_string(recs, "_sequence_field").await?;
        let sequence = recs.get(&sequence_field).await?;
        if !sequence.is_truthy() {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        let sequence = sequence.to_string();
        // `format_values = self._get_sequence_format_param(sequence)[1]`
        let (_format, format_values) = format_param_resolved(recs, &sequence).await?;
        // `sequence_number_reset = self._deduce_sequence_number_reset(sequence)`
        let reset = deduce_resolved(recs, &sequence).await?;
        // `date_start, date_end, forced_year_start, forced_year_end =
        //  self._get_sequence_date_range(sequence_number_reset)`
        let range = ret_value(
            recs.call("_get_sequence_date_range", &[v!(reset)], &Object::new()).await?,
            "_get_sequence_date_range",
        )?;
        let (date_start, date_end, forced_year_start, forced_year_end) = parse_range_tuple(&range)?;
        let year = format_values.get("year").cloned().unwrap_or(Value::Int(0));
        let year_end = format_values.get("year_end").cloned().unwrap_or(Value::Int(0));
        let year_match = (year.to_i64().unwrap_or(0) == 0
            || sequence_regex::year_match(year.to_i64().unwrap_or(0), forced_year_start.unwrap_or(date_start.year()) as i64))
            && (year_end.to_i64().unwrap_or(0) == 0
                || sequence_regex::year_match(
                    year_end.to_i64().unwrap_or(0),
                    forced_year_end.unwrap_or(date_end.year()) as i64,
                ));
        let month = format_values.get("month").cloned().unwrap_or(Value::Int(0));
        let month_match = month.to_i64().unwrap_or(0) == 0 || month.to_i64() == Some(date.month() as i64);
        Ok(Ret::Value(Value::Bool(year_match && month_match)))
    }
}

method! {
    /// `_constrains_date_sequence(self)` (sequence_mixin.py:158): refuse a
    /// date not aligned with the existing sequence number, after the
    /// `sequence.mixin.constraint_start_date` config parameter.
    pub async fn _constrains_date_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `constraint_date = fields.Date.to_date(self.env['ir.config_parameter']
        //  .sudo().get_str('sequence.mixin.constraint_start_date') or '1970-01-01')`
        let start_date = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("sequence.mixin.constraint_start_date")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        let constraint_date = to_date(&start_date)
            .or_else(|| to_date(&v!("1970-01-01")))
            .ok_or_else(|| OdooError::internal("sequence.mixin.constraint_start_date is not a date"))?;
        for record in recs.iter() {
            // `if not record._must_check_constrains_date_sequence(): continue`
            let must_check = ret_value(
                record.call("_must_check_constrains_date_sequence", &[], &Object::new()).await?,
                "_must_check_constrains_date_sequence",
            )?
            .is_truthy();
            if !must_check {
                continue;
            }
            let date_field = attr_string(&record, "_sequence_date_field").await?;
            let sequence_field = attr_string(&record, "_sequence_field").await?;
            let date = to_date(&record.get(&date_field).await?);
            let sequence = record.get(&sequence_field).await?;
            let matches = ret_value(
                record.call("_sequence_matches_date", &[], &Object::new()).await?,
                "_sequence_matches_date",
            )?
            .is_truthy();
            if sequence.is_truthy() && date.is_some() && date.unwrap() > constraint_date && !matches {
                // `record._fields[record._sequence_date_field]._description_string(self.env)`
                let date_field_string = record
                    .class()
                    .get_field(&date_field)?
                    .string
                    .clone()
                    .unwrap_or_else(|| date_field.clone());
                let formatted_date = format_date_value(&record, date.unwrap()).await?;
                return Err(OdooError::validation(format!(
                    "The {date_field_string} ({formatted_date}) you've entered isn't aligned with the existing sequence number ({sequence}). Clear the sequence number to proceed.\n\
                     To maintain date-based sequences, select entries and use the resequence option from the actions menu, available in developer mode.",
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_split_sequence(self)` (sequence_mixin.py:184): split the
    /// sequence into its prefix and number (the prefix being everything
    /// before the last digit run).
    pub async fn _compute_split_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let sequence_field = attr_string(recs, "_sequence_field").await?;
        let fixed_regex = attr_string(recs, "_sequence_fixed_regex").await?;
        if !is_builtin(SequencePattern::Fixed, &fixed_regex) {
            todo!("TODO(port): sequence_mixin.py:188 {OVERRIDE_REGEX_TODO}")
        }
        for record in recs.iter() {
            let sequence_value = record.get(&sequence_field).await?;
            let sequence = if sequence_value.is_truthy() { sequence_value.to_string() } else { String::new() };
            // `matching = re.match(regex, sequence)` — the fixed pattern
            // matches every string
            let Some((prefix, seq)) = split_sequence(&sequence) else {
                return Err(OdooError::internal(format!("the sequence {sequence:?} does not match the fixed regex")));
            };
            // `record.sequence_number = int(matching.group(1) or 0)`
            let number = seq.parse::<i64>().unwrap_or(0);
            record.set("sequence_prefix", prefix).await?;
            record.set("sequence_number", number).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_deduce_sequence_number_reset(self, name)` (sequence_mixin.py:194),
    /// `@api.model`: detect if the used sequence resets yearly, monthly,
    /// over a fiscal year range, or never.
    pub async fn _deduce_sequence_number_reset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        let reset = deduce_resolved(recs, &name).await?;
        Ok(Ret::Value(reset.into()))
    }
}

method! {
    /// `_validate_fiscalyear_difference(self, start_year, end_year)`
    /// (sequence_mixin.py:227).
    pub async fn _validate_fiscalyear_difference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let start_year: String = p.get("start_year", String::new())?;
        let end_year: String = p.get("end_year", String::new())?;
        p.done()?;
        let _ = recs;
        match validate_fiscalyear_difference(&start_year, &end_year) {
            Some(matched) => Ok(Ret::Value(Value::Bool(matched))),
            None => Err(OdooError::internal("int() of a non-numeric year")),
        }
    }
}

method! {
    /// `_make_regex_non_capturing(self, regex)` (sequence_mixin.py:230):
    /// replace the named capturing groups by non-capturing ones.
    pub async fn _make_regex_non_capturing(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let regex: String = p.get("regex", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(sequence_regex::make_regex_non_capturing(&regex))))
    }
}

method! {
    /// `_get_last_sequence_domain(self, relaxed=False)` (sequence_mixin.py:246):
    /// the SQL domain to retrieve the previous sequence number. This function
    /// should be overridden by models inheriting from this mixin.
    pub async fn _get_last_sequence_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let relaxed: bool = p.get("relaxed", false)?;
        p.done()?;
        recs.ensure_one()?;
        let _ = relaxed;
        // the base mixin accepts every record: `SQL("TRUE")`
        let sql = SQL::new("TRUE")?;
        let (code, params) = sql.sql_tuple();
        Ok(Ret::Value(v!([code, v!(params)])))
    }
}

method! {
    /// `_get_starting_sequence(self)` (sequence_mixin.py:261): a default
    /// sequence number. This function should be overridden by models
    /// heriting from this mixin. This number will be incremented so you
    /// probably want to start the sequence at 0.
    pub async fn _get_starting_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!("00000000")))
    }
}

method! {
    /// `_get_last_sequence(self, relaxed=False, with_prefix=None)`
    /// (sequence_mixin.py:272): retrieve the previous sequence, the number
    /// with the greatest alphabetical value within the domain of
    /// `_get_last_sequence_domain` — the prefix has a huge importance.
    pub async fn _get_last_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let relaxed: bool = p.get("relaxed", false)?;
        let with_prefix: Option<String> = p.opt("with_prefix")?;
        p.done()?;
        recs.ensure_one()?;
        let sequence_field = attr_string(recs, "_sequence_field").await?;
        let Some(field) = recs.class().field(&sequence_field) else {
            return Err(OdooError::validation(format!("{sequence_field} is not a stored field")));
        };
        if field.store != Some(true) {
            return Err(OdooError::validation(format!("{sequence_field} is not a stored field")));
        }
        // `query = Query(self.sudo())`
        let query = Query::new(Some(&recs.sudo(true)), None, None)?;
        // `if condition := self._get_last_sequence_domain(relaxed):`
        let condition = ret_value(
            recs.call("_get_last_sequence_domain", &[v!(relaxed)], &Object::new()).await?,
            "_get_last_sequence_domain",
        )?;
        if let Some(parts) = condition.as_slice() {
            if parts.len() == 2 {
                let code = parts[0].to_string();
                // the truthiness of an SQL value is the truthiness of its code
                let truthy = SQL::new(&code)?.is_truthy();
                if truthy {
                    let params: Vec<Value> = parts[1].as_slice().map(<[Value]>::to_vec).unwrap_or_default();
                    let args = params.into_iter().map(SqlArg::Value).collect::<Vec<_>>();
                    query.add_where(SQL::format(code, args)?)?;
                }
            }
        }
        // `if self._origin.id: query.add_where(SQL("id != %s", self._origin.id))`
        if let Some(origin_id) = origin_id_of(recs) {
            query.add_where(SQL::format("id != %s", [SqlArg::Value(Value::Int(origin_id))])?)?;
        }
        let table = query.table();
        let sequence_prefix = table.get_field_sql("sequence_prefix").await?;
        // add prefix restriction with the same query
        if let Some(with_prefix) = with_prefix {
            query.add_where(SQL::format(
                "%s = %s",
                [SqlArg::Sql(sequence_prefix), SqlArg::Value(Value::from(with_prefix))],
            )?)?;
        } else {
            query.set_order(Some(SQL::new("id DESC")?));
            query.set_limit(Some(1));
            let subselect = query.subselect(&[sequence_prefix.clone()])?;
            query.add_where(SQL::format(
                "%s = %s",
                [SqlArg::Sql(sequence_prefix), SqlArg::Sql(subselect)],
            )?)?;
        }
        query.set_order(Some(SQL::format(
            "%s DESC",
            [SqlArg::Sql(table.get_field_sql("sequence_number").await?)],
        )?));
        query.set_limit(Some(1));
        let select = query.select(&[table.get_field_sql(&sequence_field).await?])?;
        let rows = recs.env().execute_query(&select).await?;
        match rows.into_iter().next().and_then(|mut row| (!row.is_empty()).then(|| row.remove(0))) {
            Some(value) => Ok(Ret::Value(value)),
            None => Ok(Ret::None),
        }
    }
}

method! {
    /// `_get_sequence_format_param(self, previous)` (sequence_mixin.py:314):
    /// the Python format and format values for the sequence, as the
    /// `(format_string, format_values)` pair.
    pub async fn _get_sequence_format_param(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let previous: String = p.get("previous", String::new())?;
        p.done()?;
        let (format, values) = format_param_resolved(recs, &previous).await?;
        Ok(Ret::Value(Value::Tuple(vec![Value::from(format), Value::Object(values)])))
    }
}

method! {
    /// `_locked_increment(self, format_string, format_values)`
    /// (sequence_mixin.py:357): increment the sequence for the given format,
    /// locking it in the database through its unique constraint and caching
    /// the values in the transaction cache once the lock is taken.
    pub async fn _locked_increment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let format_string: String = p.get("format_string", String::new())?;
        let format_values: Object = p.get("format_values", Object::new())?;
        p.done()?;
        recs.ensure_one()?;
        let mut format_values = format_values;
        // `seq = format_values.pop('seq')`
        let mut seq = format_values
            .shift_remove("seq")
            .and_then(|value| value.to_i64())
            .ok_or_else(|| OdooError::internal("format_values['seq'] is missing"))?;
        // `cache_key = (format_string.format(**format_values, seq=0),
        //  self._sequence_index and self[self._sequence_index])`
        let key_head = format_sequence(&format_string, &format_values, v!(0))?;
        let sequence_index = attr_value(recs, "_sequence_index").await?;
        let index_repr = if sequence_index.is_truthy() {
            recs.get(&sequence_index.to_string()).await?.py_repr()
        } else {
            Value::Bool(false).py_repr()
        };
        let cache_key = format!("{key_head}\u{1}{index_repr}");
        let hit = cr_cache_object(recs.env().cr(), SEQUENCE_CACHE_KEY, |object| {
            match object.get_mut(&cache_key) {
                Some(value) => {
                    let next = value.to_i64().unwrap_or(0) + 1;
                    *value = Value::Int(next);
                    Ok(Value::Int(next))
                }
                None => Ok(Value::Bool(false)),
            }
        })?;
        if let Some(hit) = hit.to_i64() {
            return Ok(Ret::Value(Value::from(format_sequence(&format_string, &format_values, Value::Int(hit))?)));
        }

        recs.flush_recordset(None).await?;
        let id = db_id(&recs.id()?)?;
        let table = recs.class().table();
        let sequence_field = attr_string(recs, "_sequence_field").await?;
        // By updating a row covered by the sequence's UNIQUE constraint, the
        // transaction acquires an exclusive lock on the corresponding B-tree
        // index entry (see the Python comments of sequence_mixin.py:384-410).
        let mut sp = recs.env().cr().savepoint(false).await?;
        loop {
            seq += 1;
            let sequence = format_sequence(&format_string, &format_values, Value::Int(seq))?;
            let update = SQL::format(
                "UPDATE %s SET %s = %s WHERE id = %s",
                [
                    SqlArg::Sql(SQL::identifier(&table)?),
                    SqlArg::Sql(SQL::identifier(&sequence_field)?),
                    SqlArg::Value(Value::from(sequence.clone())),
                    SqlArg::Value(Value::Int(id)),
                ],
            )?;
            match recs.env().cr().execute_sql(&update).await {
                Ok(()) => {
                    cr_cache_object(recs.env().cr(), SEQUENCE_CACHE_KEY, |object| {
                        object.insert(cache_key.clone(), Value::Int(seq));
                        Ok(Value::Bool(true))
                    })?;
                    sp.release().await?;
                    return Ok(Ret::Value(Value::from(sequence)));
                }
                // `except (pgerrors.ExclusionViolation, pgerrors.UniqueViolation): sp.rollback()`
                Err(err) => {
                    let violation = matches!(
                        &err,
                        OdooError::Sql(sql_error)
                            if matches!(
                                sql_error.kind,
                                odoo::SqlErrorKind::UniqueViolation | odoo::SqlErrorKind::ExclusionViolation
                            ),
                    );
                    if violation {
                        sp.rollback().await?;
                        continue;
                    }
                    let _ = sp.close(true).await;
                    return Err(err);
                }
            }
        }
    }
}

method! {
    /// `_set_next_sequence(self)` (sequence_mixin.py:427): set the next
    /// sequence, ensuring the field is set both in the ORM and in the
    /// database.
    pub async fn _set_next_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `format_string, format_values = self._get_next_sequence_format()`
        let next_format = ret_value(
            recs.call("_get_next_sequence_format", &[], &Object::new()).await?,
            "_get_next_sequence_format",
        )?;
        let Some(parts) = next_format.as_slice() else {
            return Err(OdooError::internal("_get_next_sequence_format did not return a pair"));
        };
        let format_string = parts[0].to_string();
        let format_values = parts[1].as_object().cloned().unwrap_or_default();
        // `sequence = self._locked_increment(format_string, format_values)`
        let sequence = ret_value(
            recs.call(
                "_locked_increment",
                &[Value::from(format_string), Value::Object(format_values)],
                &Object::new(),
            )
            .await?,
            "_locked_increment",
        )?;
        let sequence_field = attr_string(recs, "_sequence_field").await?;
        // `self.with_context(clear_sequence_mixin_cache=False)[self._sequence_field] = sequence`
        recs
            .with_context(vals! {"clear_sequence_mixin_cache": false})
            .set(&sequence_field, sequence.clone())
            .await?;

        // the triggers of the sequence field: add the fields computing from
        // it (through their inverses) to the recompute queue. The registry is
        // read-only once set up: the snapshot is taken under the cache lock
        // and the awaits run without it (a MutexGuard is not Send).
        let registry = recs.env().registry();
        let sequence_field_key: FieldKey = field_key(recs.model_name(), &sequence_field);
        let field_inverses = registry.field_inverses()?;
        let triggers_snapshot: Vec<(Vec<FieldKey>, Vec<FieldKey>)> = {
            let triggers_guard = registry.field_triggers_cache();
            match triggers_guard.as_ref().and_then(|triggers| triggers.get(&sequence_field_key)) {
                Some(paths) => paths
                    .iter()
                    .map(|(path, fields)| (path.clone(), fields.iter().cloned().collect()))
                    .collect(),
                None => Vec::new(),
            }
        };
        for (path, triggered_fields) in triggers_snapshot {
            for triggered_field_key in triggered_fields {
                let Ok(triggered_class) = registry_model(registry, &triggered_field_key.0) else { continue };
                let Some(triggered_field) = triggered_class.fields.get(&triggered_field_key.1) else { continue };
                // `if not triggered_field.store or not triggered_field.compute: continue`
                if !(triggered_field.store == Some(true) && triggered_field.compute.is_some()) {
                    continue;
                }
                // `for field in registry.field_inverses[inverse_field[0]] if inverse_field else [None]`
                let inverses: Vec<Option<FieldKey>> = if path.is_empty() {
                    vec![None]
                } else {
                    field_inverses.get(&path[0]).iter().map(|key| Some(key.clone())).collect()
                };
                for inverse_key in inverses {
                    let target = match &inverse_key {
                        Some(inverse_key) => {
                            // `self[field.name]`: the records the inverse
                            // field of the trigger points to
                            let Some(inverse_class) = registry.models.get(&inverse_key.0) else { continue };
                            let Some(inverse_field) = inverse_class.fields.get(&inverse_key.1) else { continue };
                            let comodel = inverse_field.comodel().unwrap_or(inverse_key.0.as_str()).to_string();
                            let value = recs.get(&inverse_key.1).await?;
                            recs.env().model(&comodel).browse(ids_of_value(&value))
                        }
                        None => recs.clone(),
                    };
                    recs.env().add_to_compute(&triggered_field_key, &target)?;
                }
            }
        }
        // `self._compute_split_sequence()`
        recs.call("_compute_split_sequence", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_next_sequence_format(self)` (sequence_mixin.py:451): the next
    /// sequence format and its values, from the last used sequence or the
    /// starting one.
    pub async fn _get_next_sequence_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `last_sequence = self._get_last_sequence()`
        let last_sequence = ret_value(
            recs.call("_get_last_sequence", &[], &Object::new()).await?,
            "_get_last_sequence",
        )?;
        let new = !last_sequence.is_truthy();
        let mut last_sequence = last_sequence;
        if new {
            // `last_sequence = self._get_last_sequence(relaxed=True) or self._get_starting_sequence()`
            last_sequence = ret_value(
                recs.call("_get_last_sequence", &[], &vals! {"relaxed": true}).await?,
                "_get_last_sequence",
            )?;
            if !last_sequence.is_truthy() {
                last_sequence = ret_value(
                    recs.call("_get_starting_sequence", &[], &Object::new()).await?,
                    "_get_starting_sequence",
                )?;
            }
        }
        // `format_string, format_values = self._get_sequence_format_param(last_sequence)`
        let format_param = ret_value(
            recs.call("_get_sequence_format_param", &[last_sequence.clone()], &Object::new()).await?,
            "_get_sequence_format_param",
        )?;
        let Some(parts) = format_param.as_slice() else {
            return Err(OdooError::internal("_get_sequence_format_param did not return a pair"));
        };
        let format_string = parts[0].to_string();
        let mut format_values = parts[1].as_object().cloned().unwrap_or_default();
        if new {
            let reset = deduce_resolved(recs, &last_sequence.to_string()).await?;
            let range = ret_value(
                recs.call("_get_sequence_date_range", &[v!(reset)], &Object::new()).await?,
                "_get_sequence_date_range",
            )?;
            let (date_start, date_end, forced_year_start, forced_year_end) = parse_range_tuple(&range)?;
            let year_length = format_values.get("year_length").and_then(Value::as_i64).unwrap_or(0);
            let year_end_length = format_values.get("year_end_length").and_then(Value::as_i64).unwrap_or(0);
            format_values.insert("seq".to_string(), v!(0));
            format_values.insert(
                "year".to_string(),
                Value::Int(sequence_regex::truncate_year_to_length(
                    forced_year_start.unwrap_or(date_start.year()) as i64,
                    year_length.max(0) as usize,
                )),
            );
            format_values.insert(
                "year_end".to_string(),
                Value::Int(sequence_regex::truncate_year_to_length(
                    forced_year_end.unwrap_or(date_end.year()) as i64,
                    year_end_length.max(0) as usize,
                )),
            );
            let date_field = attr_string(recs, "_sequence_date_field").await?;
            // `format_values['month'] = self[self._sequence_date_field].month`
            let month = to_date(&recs.get(&date_field).await?)
                .ok_or_else(|| OdooError::internal(format!("the {date_field} of the record is not a date")))?
                .month();
            format_values.insert("month".to_string(), Value::Int(month as i64));
        }
        Ok(Ret::Value(Value::Tuple(vec![Value::from(format_string), Value::Object(format_values)])))
    }
}

method! {
    /// `_is_last_from_seq_chain(self)` (sequence_mixin.py:477): whether the
    /// record is the last element of its sequence chain.
    pub async fn _is_last_from_seq_chain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `last_sequence = self._get_last_sequence(with_prefix=self.sequence_prefix)`
        let prefix = recs.get("sequence_prefix").await?;
        let last_sequence = ret_value(
            recs.call("_get_last_sequence", &[], &vals! {"with_prefix": prefix}).await?,
            "_get_last_sequence",
        )?;
        if !last_sequence.is_truthy() {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        // `seq_format, seq_format_values = self._get_sequence_format_param(last_sequence)`
        let format_param = ret_value(
            recs.call("_get_sequence_format_param", &[last_sequence], &Object::new()).await?,
            "_get_sequence_format_param",
        )?;
        let Some(parts) = format_param.as_slice() else {
            return Err(OdooError::internal("_get_sequence_format_param did not return a pair"));
        };
        let seq_format = parts[0].to_string();
        let mut seq_format_values = parts[1].as_object().cloned().unwrap_or_default();
        let seq = seq_format_values.get("seq").cloned().unwrap_or(Value::Int(0));
        seq_format_values.insert("seq".to_string(), Value::Int(seq.to_i64().unwrap_or(0) + 1));
        // `return seq_format.format(**seq_format_values) == self.name`
        let formatted = format_sequence(&seq_format, &seq_format_values, seq_format_values.get("seq").cloned().unwrap())?;
        let name = recs.get("name").await?;
        Ok(Ret::Value(Value::Bool(formatted == name.to_string())))
    }
}

method! {
    /// `_is_end_of_seq_chain(self)` (sequence_mixin.py:489): whether all the
    /// records are the last ones of their sequence chains (they are
    /// deletable).
    pub async fn _is_end_of_seq_chain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let sequence_field = attr_string(recs, "_sequence_field").await?;
        // `batched = defaultdict(lambda: {'last_rec': self.browse(), 'seq_list': []})`
        // keyed by `(seq_format, frozendict(format_values))`; the port keys
        // the batch by the format string and the canonical JSON of the values
        let mut batched: Vec<(String, Records, Vec<i64>)> = Vec::new();
        let batch_index_of = |key: &str, batched: &mut Vec<(String, Records, Vec<i64>)>| -> usize {
            match batched.iter().position(|(batch_key, _last, _seqs)| batch_key == key) {
                Some(index) => index,
                None => {
                    batched.push((key.to_string(), recs.browse(()), Vec::new()));
                    batched.len() - 1
                }
            }
        };
        // `for record in self.filtered(lambda x: x[x._sequence_field]):`
        for record in recs.iter() {
            let sequence = record.get(&sequence_field).await?;
            if !sequence.is_truthy() {
                continue;
            }
            let format_param = ret_value(
                record.call("_get_sequence_format_param", &[sequence], &Object::new()).await?,
                "_get_sequence_format_param",
            )?;
            let Some(parts) = format_param.as_slice() else {
                return Err(OdooError::internal("_get_sequence_format_param did not return a pair"));
            };
            let seq_format = parts[0].to_string();
            let mut format_values = parts[1].as_object().cloned().unwrap_or_default();
            // `seq = format_values.pop('seq')`
            let seq = format_values
                .shift_remove("seq")
                .ok_or_else(|| OdooError::internal("format_values['seq'] is missing"))?;
            let key = format!(
                "{}\u{1}{}",
                seq_format,
                odoo_tools::misc::hash::py_json_dumps(&Value::Object(format_values))?,
            );
            let index = batch_index_of(&key, &mut batched);
            batched[index].2.push(seq.to_i64().unwrap_or(0));
            // `if batch['last_rec'].sequence_number <= record.sequence_number:`
            // (an empty recordset reads False, i.e. 0)
            let last_number = match batched[index].1.is_empty() {
                true => 0,
                false => batched[index].1.get("sequence_number").await?.to_i64().unwrap_or(0),
            };
            let record_number = record.get("sequence_number").await?.to_i64().unwrap_or(0);
            if last_number <= record_number {
                batched[index].1 = record;
            }
        }
        for (_key, last_rec, seq_list) in &batched {
            // The sequences we are deleting are not sequential
            let max = seq_list.iter().max().copied().unwrap_or(0);
            let min = seq_list.iter().min().copied().unwrap_or(0);
            if max - min != seq_list.len() as i64 - 1 {
                return Ok(Ret::Value(Value::Bool(false)));
            }
            // last_rec must have the highest number in the database
            let is_last = ret_value(
                last_rec.call("_is_last_from_seq_chain", &[], &Object::new()).await?,
                "_is_last_from_seq_chain",
            )?
            .is_truthy();
            if !is_last {
                return Ok(Ret::Value(Value::Bool(false)));
            }
        }
        Ok(Ret::Value(Value::Bool(true)))
    }
}

// ---------------------------------------------------------------------------
// Tests — the pure logic of the mixin (the regex machinery is covered by
// `sequence_regex.rs`; these run the registered methods on a fixture).
// ---------------------------------------------------------------------------

#[cfg(test)]
    mod tests {
    use std::sync::Arc;

    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::sequence_regex::builtin_regex;

    /// A `sequence.mixin` model fixture carrying the fields and methods of
    /// the mixin (like an `account.move` would inherit them), on a null
    /// cursor, with the fake `ir.config_parameter` / `res.lang` the
    /// constraint and its message go through.
    fn test_env() -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("sequence.mixin", ModelMeta::new("sequence.mixin"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name").string("Number").store(true));
        class.fields.insert("date".into(), FieldDef::date("date").string("Date"));
        // the log-access columns `write` stamps (BaseModel default true)
        class.fields.insert("write_uid".into(), FieldDef::many2one("write_uid", "res.users"));
        class.fields.insert("write_date".into(), FieldDef::datetime("write_date"));
        let mut prefix = FieldDef::char("sequence_prefix").compute("_compute_split_sequence").store(true);
        prefix.setup_attrs("sequence.mixin", "sequence_prefix");
        class.fields.insert("sequence_prefix".into(), prefix);
        let mut number = FieldDef::integer("sequence_number").compute("_compute_split_sequence").store(true);
        number.setup_attrs("sequence.mixin", "sequence_number");
        class.fields.insert("sequence_number".into(), number);
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in super::super::sequence_mixin::SequenceMixin.methods() {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("sequence.mixin", Arc::new(class));

        // a fake `ir.config_parameter` whose `get_str` answers '' (no
        // constraint start date configured)
        let mut config = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        config.fields.insert("id".into(), FieldDef::id());
        install(&mut config, vec![Method::new("get_str", fake_get_str)]);
        registry.set_model("ir.config_parameter", Arc::new(config));
        // a fake `res.lang` answering the built-in en_US data
        let mut lang = ModelClass::new("res.lang", ModelMeta::new("res.lang"));
        lang.fields.insert("id".into(), FieldDef::id());
        install(&mut lang, vec![Method::new("_get_data", fake_lang_data)]);
        registry.set_model("res.lang", Arc::new(lang));
        // a `res.users` stub: the log-access columns of `write` point to it
        let mut user = ModelClass::new("res.users", ModelMeta::new("res.users"));
        user.fields.insert("id".into(), FieldDef::id());
        install(&mut user, Vec::new());
        registry.set_model("res.users", Arc::new(user));

        odoo_orm::environments::Environment::null_cursor(Arc::new(registry))
    }

    /// The base methods, then the unit's methods in front of them.
    fn install(class: &mut ModelClass, methods: Vec<Method>) {
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in methods {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
    }

    // The fake `ir.config_parameter.get_str`: the parameter is not set.
    method! {
        async fn fake_get_str(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _key: String = p.get("key", String::new())?;
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!("")))
        }
    }

    // The fake `res.lang._get_data`: the built-in en_US data.
    method! {
        async fn fake_lang_data(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let code: String = p.get("code", String::new())?;
            p.done()?;
            if code != "en_US" {
                return Ok(Ret::Value(Value::Bool(false)));
            }
            Ok(Ret::Value(Value::Object(vals! {
                "id": 1,
                "code": "en_US",
                "date_format": "MM/dd/YYYY",
                "time_format": "HH:mm:ss",
                "decimal_point": ".",
                "thousands_sep": ",",
                "grouping": "[3, 0]",
            })))
        }
    }

    async fn record_with(env: &Environment, id: i64, name: &str, date: &str) -> Records {
        let class = env.registry().models.get("sequence.mixin").unwrap().clone();
        let recs = Records::new(env.clone(), class, vec![Id::Db(id)]);
        recs.new_record(vals! {"name": name, "date": date}, None, None).await.unwrap()
    }

    async fn call_value(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.unwrap() {
            Ret::Value(value) => value,
            Ret::None => Value::Bool(false),
            Ret::Records(_) => panic!("{method} did not return a value"),
        }
    }

    #[tokio::test]
    async fn test_class_attributes_are_the_python_defaults() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        assert_eq!(call_value(&recs, "_sequence_field", &[]).await, v!("name"));
        assert_eq!(call_value(&recs, "_sequence_date_field", &[]).await, v!("date"));
        assert_eq!(call_value(&recs, "_sequence_index", &[]).await, Value::Bool(false));
        assert_eq!(call_value(&recs, "_sequence_fixed_regex", &[]).await, v!(builtin_regex(SequencePattern::Fixed)));
        assert_eq!(
            call_value(&recs, "_sequence_yearly_regex", &[]).await,
            v!(builtin_regex(SequencePattern::Yearly)),
        );
        assert_eq!(call_value(&recs, "_must_check_constrains_date_sequence", &[]).await, Value::Bool(true));
        assert_eq!(call_value(&recs, "_get_starting_sequence", &[]).await, v!("00000000"));
    }

    #[tokio::test]
    async fn test_deduce_and_format_param_through_the_dispatch() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        assert_eq!(call_value(&recs, "_deduce_sequence_number_reset", &[v!("INV/2025/00001")]).await, v!("year"));
        assert_eq!(call_value(&recs, "_deduce_sequence_number_reset", &[v!("1234567")]).await, v!("never"));
        let param = call_value(&recs, "_get_sequence_format_param", &[v!("INV/2025/00001")]).await;
        let parts = param.as_slice().unwrap();
        assert_eq!(parts[0], v!("{prefix1}{year:0{year_length}d}{prefix2}{seq:0{seq_length}d}{suffix}"));
        let values = parts[1].as_object().unwrap();
        assert_eq!(values.get("prefix1"), Some(&v!("INV/")));
        assert_eq!(values.get("year"), Some(&v!(2025)));
        assert_eq!(values.get("seq"), Some(&v!(1)));
        assert_eq!(values.get("seq_length"), Some(&v!(5)));
    }

    #[tokio::test]
    async fn test_sequence_matches_date() {
        let env = test_env();
        // a yearly sequence matching its date
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        assert_eq!(call_value(&recs, "_sequence_matches_date", &[]).await, Value::Bool(true));
        // a yearly sequence with the wrong year
        let recs = record_with(&env, 2, "INV/2024/00001", "2025-06-15").await;
        assert_eq!(call_value(&recs, "_sequence_matches_date", &[]).await, Value::Bool(false));
        // no name: trivially matching
        let recs = record_with(&env, 3, "", "2025-06-15").await;
        assert_eq!(call_value(&recs, "_sequence_matches_date", &[]).await, Value::Bool(true));
        // no date: trivially matching
        let recs = record_with(&env, 4, "INV/2025/00001", "").await;
        assert_eq!(call_value(&recs, "_sequence_matches_date", &[]).await, Value::Bool(true));
        // a monthly sequence with the wrong month
        let recs = record_with(&env, 5, "INV/2017/02/00001", "2017-03-01").await;
        assert_eq!(call_value(&recs, "_sequence_matches_date", &[]).await, Value::Bool(false));
        // a monthly sequence with the right month
        let recs = record_with(&env, 6, "INV/2017/02/00001", "2017-02-20").await;
        assert_eq!(call_value(&recs, "_sequence_matches_date", &[]).await, Value::Bool(true));
        // a fiscal-year-range sequence (years 15-16): the base mixin's
        // `year_range` reset uses the calendar year of the record, so no
        // single year can match both ends — the base returns False (the
        // fiscal-year range is the account.move override's job)
        let recs = record_with(&env, 7, "JRNL/15-16/00001", "2015-06-15").await;
        assert_eq!(call_value(&recs, "_sequence_matches_date", &[]).await, Value::Bool(false));
    }

    #[tokio::test]
    async fn test_get_sequence_date_range() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        let range = call_value(&recs, "_get_sequence_date_range", &[v!("year")]).await;
        let parts = range.as_slice().unwrap();
        assert_eq!(parts[0], Value::Date(NaiveDate::from_ymd_opt(2025, 1, 1).unwrap()));
        assert_eq!(parts[1], Value::Date(NaiveDate::from_ymd_opt(2025, 12, 31).unwrap()));
        assert_eq!(parts[2], Value::Null);
        assert_eq!(parts[3], Value::Null);
        let range = call_value(&recs, "_get_sequence_date_range", &[v!("month")]).await;
        let parts = range.as_slice().unwrap();
        assert_eq!(parts[0], Value::Date(NaiveDate::from_ymd_opt(2025, 6, 1).unwrap()));
        assert_eq!(parts[1], Value::Date(NaiveDate::from_ymd_opt(2025, 6, 30).unwrap()));
        let range = call_value(&recs, "_get_sequence_date_range", &[v!("never")]).await;
        let parts = range.as_slice().unwrap();
        assert_eq!(parts[0], Value::Date(NaiveDate::from_ymd_opt(1, 1, 1).unwrap()));
        assert_eq!(parts[1], Value::Date(NaiveDate::from_ymd_opt(9999, 12, 31).unwrap()));
        // an unknown reset is a NotImplementedError
        let err = recs
            .call("_get_sequence_date_range", &[v!("week")], &Object::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("NotImplementedError"), "{err}");
    }

    #[tokio::test]
    async fn test_compute_split_sequence_splits_prefix_and_number() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        recs.call("_compute_split_sequence", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("sequence_prefix").await.unwrap(), v!("INV/2025/"));
        assert_eq!(recs.get("sequence_number").await.unwrap(), v!(1));
        // a falsy name: empty prefix, number 0
        let recs = record_with(&env, 2, "", "2025-06-15").await;
        recs.call("_compute_split_sequence", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("sequence_prefix").await.unwrap(), v!(""));
        assert_eq!(recs.get("sequence_number").await.unwrap(), v!(0));
    }

    #[tokio::test]
    async fn test_constrains_date_sequence_rejects_a_mismatched_date() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2024/00001", "2025-06-15").await;
        let err = recs.call("_constrains_date_sequence", &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("isn't aligned with the existing sequence number"), "{err}");
        // a matching date passes
        let recs = record_with(&env, 2, "INV/2025/00001", "2025-06-15").await;
        recs.call("_constrains_date_sequence", &[], &Object::new()).await.unwrap();
    }

    #[tokio::test]
    async fn test_year_match_and_truncate_and_fiscalyear_difference() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        assert_eq!(call_value(&recs, "_year_match", &[v!(25), v!(2025)]).await, Value::Bool(true));
        assert_eq!(call_value(&recs, "_year_match", &[v!(24), v!(2025)]).await, Value::Bool(false));
        assert_eq!(call_value(&recs, "_truncate_year_to_length", &[v!(2025), v!(2)]).await, v!(25));
        assert_eq!(
            call_value(&recs, "_validate_fiscalyear_difference", &[v!("2015"), v!("2016")]).await,
            Value::Bool(true),
        );
        assert_eq!(
            call_value(&recs, "_validate_fiscalyear_difference", &[v!("2015"), v!("2018")]).await,
            Value::Bool(false),
        );
        assert_eq!(
            call_value(&recs, "_make_regex_non_capturing", &[v!("^(?P<prefix1>.*?)(?P<seq>\\d*)$")]).await,
            v!("^(?:.*?)(?:\\d*)$"),
        );
    }

    #[tokio::test]
    async fn test_get_last_sequence_without_rows_is_falsy() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        // the null cursor returns no rows: no previous sequence
        let last = recs.call("_get_last_sequence", &[], &Object::new()).await.unwrap();
        assert!(matches!(last, Ret::None));
        // the domain of the base mixin is TRUE
        let domain = call_value(&recs, "_get_last_sequence_domain", &[v!(false)]).await;
        let parts = domain.as_slice().unwrap();
        assert_eq!(parts[0], v!("TRUE"));
        // on a stored char field the guard passes; a non-stored one raises
        let err_on_missing = recs.call("_get_last_sequence", &[], &vals! {"relaxed": true}).await;
        assert!(err_on_missing.is_ok());
    }

    #[tokio::test]
    async fn test_get_next_sequence_format_from_the_starting_sequence() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        // no previous sequence: the relaxed search and the starting sequence
        // give the never-reset format, with seq 0 and the record's month
        let param = call_value(&recs, "_get_next_sequence_format", &[]).await;
        let parts = param.as_slice().unwrap();
        assert_eq!(parts[0], v!("{prefix1}{seq:0{seq_length}d}{suffix}"));
        let values = parts[1].as_object().unwrap();
        assert_eq!(values.get("seq"), Some(&v!(0)));
        // "00000000" is one digit run: prefix1 is empty and seq 0 after the
        // int conversion, the month is the record date's one
        assert_eq!(values.get("prefix1"), Some(&v!("")));
        assert_eq!(values.get("month"), Some(&v!(6)));
    }

    #[tokio::test]
    async fn test_is_last_from_seq_chain_without_a_previous_sequence() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        // no previous sequence in the chain: this record is the last one
        assert_eq!(call_value(&recs, "_is_last_from_seq_chain", &[]).await, Value::Bool(true));
    }

    #[tokio::test]
    async fn test_sequence_cache_snapshot_and_write_clears_it() {
        let env = test_env();
        let recs = record_with(&env, 1, "INV/2025/00001", "2025-06-15").await;
        // the cache starts empty
        let cache = call_value(&recs, "_get_sequence_cache", &[]).await;
        assert!(cache.as_object().unwrap().is_empty());
        // `write` of the sequence field clears the cache (an empty write goes
        // through the super call — the null cursor accepts it)
        cr_cache_object(env.cr(), SEQUENCE_CACHE_KEY, |object| {
            object.insert("k".to_string(), v!(1));
            Ok(Value::Bool(true))
        })
        .unwrap();
        let write_result = recs.call("write", &[vals! {"name": "INV/2025/00002"}.into()], &Object::new()).await;
        let err = match write_result {
            Ok(_) => None,
            Err(err) => Some(err.to_string()),
        };
        if let Some(err) = err {
            panic!("write failed in the fixture: {err}");
        }
        let cache = call_value(&recs, "_get_sequence_cache", &[]).await;
        assert!(cache.as_object().unwrap().is_empty());
    }
}
