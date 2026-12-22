//! Port of `odoo/addons/base/models/res_currency.py` (unit base-res-currency).
//!
//! The unit also ports `res_lang.py`, in the `res_lang` submodule
//! (`res_currency/res_lang.rs`); `defs()` lists the classes of both Python
//! files in the order of the Python tree.

// The `res_lang.py` port lives in the `res_currency/` subdirectory; the
// explicit `#[path]` keeps the resolution identical in the addon crate (where
// this file is `models/res_currency.rs`) and in the unit scratch crate (where
// it is included through `#[path]`).
#[path = "res_currency/res_lang.rs"]
pub mod res_lang;

use std::sync::Arc;

use chrono::NaiveDate;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FloatDigits, SelectionSpec};
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::models_cached::{self, CachedSpec};
use odoo_orm::prelude::*;
use odoo_orm::query::{Query, TableOrName, TableSQL};
use odoo_tools::float_utils::{float_compare, float_is_zero, float_round, RoundingMethod};
use odoo_tools::sql::{SQL, SqlArg};

use res_lang::lang_info_for_env;

/// `_logger = logging.getLogger(__name__)`.
fn logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.res_currency")
}

// ---------------------------------------------------------------------------
// Module-level helpers (res_currency.py:22-48).
// ---------------------------------------------------------------------------

/// `_num2words_plain_cardinal(number, lang)` (res_currency.py:22): no
/// currency-aware data available for (lang, currency): fall back to a plain
/// cardinal conversion, combined with the currency's own (single-form,
/// non-inflected) translated unit/subunit label.
fn _num2words_plain_cardinal(number: i64, lang: &str) -> String {
    let _ = (number, lang);
    todo!("TODO(port): res_currency.py:22 requires the `num2words` Python library (no Rust equivalent in the workspace dependencies)")
}

/// `_num2words_currency_amount(number, lang, currency_code, subunit,
/// fallback_label)` (res_currency.py:32): prefer num2words' own currency-aware
/// inflection when it has data for this (lang, currency) pair: it knows the
/// grammatical gender and plural forms of amounts that a single translated
/// label can't express.
///
/// Returns `(words, label)`.
fn _num2words_currency_amount(
    number: i64,
    lang: &str,
    currency_code: &str,
    subunit: bool,
    fallback_label: String,
) -> (String, String) {
    let _ = (number, lang, currency_code, subunit);
    let _ = fallback_label;
    todo!("TODO(port): res_currency.py:32 requires the `num2words` Python library (no Rust equivalent in the workspace dependencies)")
}

// ---------------------------------------------------------------------------
// Pure helpers shared by the methods (kept side-effect free for the tests).
// ---------------------------------------------------------------------------

/// `int(math.ceil(math.log10(1/currency.rounding)))`
/// (`_compute_decimal_places`, res_currency.py:246).
fn decimal_places_of_rounding(rounding: f64) -> i64 {
    (1.0 / rounding).log10().ceil() as i64
}

/// `tools.float_round(amount, precision_rounding=self.rounding)` (`round`,
/// res_currency.py:289).
fn round_by_rounding(amount: f64, rounding: f64) -> OdooResult<f64> {
    float_round(amount, None, Some(rounding), RoundingMethod::HalfUp)
}

/// Convert a dynamic `date` argument (`None`, a `date` or an ISO string, as
/// the Python callers pass either) into a `NaiveDate`.
fn date_of_value(value: Option<&Value>) -> OdooResult<Option<NaiveDate>> {
    let Some(value) = value.filter(|v| v.is_truthy()) else {
        return Ok(None);
    };
    if let Some(date) = value.as_date() {
        return Ok(Some(date));
    }
    let Some(text) = value.as_str() else {
        return Err(OdooError::internal(format!(
            "invalid date value {}",
            value.py_repr()
        )));
    };
    odoo::value::parse_date(text)
        .map(Some)
        .ok_or_else(|| OdooError::internal(format!("invalid date string {text:?}")))
}

/// The `rates` mapping of [`get_rates`] as a `Value`
/// (`{currency_id: [rate, rate_date]}`).
fn rates_to_value(rates: &[(i64, (f64, Option<NaiveDate>))]) -> Value {
    let mut object = Object::new();
    for (id, (rate, date)) in rates {
        let date = match date {
            Some(date) => Value::Date(*date),
            None => null,
        };
        object.insert(id.to_string(), Value::from_vec([Value::from(*rate), date]));
    }
    Value::Object(object)
}

/// The inverse of [`rates_to_value`].
fn rates_of_value(value: &Value) -> OdooResult<Vec<(i64, (f64, Option<NaiveDate>))>> {
    let Some(object) = value.as_object() else {
        return Err(OdooError::internal("expected a mapping of currency rates"));
    };
    let mut rates = Vec::with_capacity(object.len());
    for (key, entry) in object {
        let id: i64 = key
            .parse()
            .map_err(|_| OdooError::internal(format!("bad currency id {key:?} in rates cache")))?;
        let rate = entry.idx(0).and_then(Value::as_f64).unwrap_or(1.0);
        let date = entry.idx(1).and_then(Value::as_date);
        rates.push((id, (rate, date)));
    }
    Ok(rates)
}

// ---------------------------------------------------------------------------
// ResCurrency (res_currency.py:51-396).
// ---------------------------------------------------------------------------

/// `ResCurrency(models.CachedModel)`: `_name = 'res.currency'`.
pub struct ResCurrency;

impl ModelDef for ResCurrency {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.currency")
            .description("Currency")
            .order("active desc, name")
            // `_unique_name` (res_currency.py:87)
            .sql_constraint(SqlConstraint::new(
                "unique_name",
                "unique (name)",
                "The currency code must be unique!",
            ))
            // `_rounding_gt_zero` (res_currency.py:91)
            .sql_constraint(SqlConstraint::new(
                "rounding_gt_zero",
                "CHECK (rounding>0)",
                "The rounding factor must be greater than 0!",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Note: 'code' column was removed as of v6.0, the 'name' should now hold the ISO code.
            FieldDef::char("name")
                .string("Currency")
                .size(3)
                .required(true)
                .help("Currency Code (ISO 4217)"),
            FieldDef::integer("iso_numeric")
                .string("Currency numeric code.")
                .help("Currency Numeric Code (ISO 4217)."),
            FieldDef::char("full_name").string("Name"),
            FieldDef::char("symbol")
                .help("Currency sign, to be used when printing amounts.")
                .required(true),
            FieldDef::float("rate")
                .compute("_compute_current_rate")
                .string("Current Rate")
                .digits(false)
                .help("The rate of the currency to the currency of rate 1."),
            FieldDef::float("inverse_rate")
                .compute("_compute_current_rate")
                .digits(false)
                .readonly(true)
                .help("The currency of rate 1 to the rate of the currency."),
            FieldDef::char("rate_string").compute("_compute_current_rate"),
            FieldDef::date("rate_date")
                .string("Last Rate Update")
                .compute("_compute_current_rate"),
            FieldDef::one2many("rate_ids", "res.currency.rate", "currency_id").string("Rates"),
            FieldDef::float("rounding")
                .string("Rounding Factor")
                .digits(FloatDigits::Pair(12, 6))
                .default(v!(0.01))
                .help("Amounts in this currency are rounded off to the nearest multiple of the rounding factor."),
            FieldDef::integer("decimal_places")
                .compute("_compute_decimal_places")
                .store(true)
                .help("Decimal places taken into account for operations on amounts in this currency. It is determined by the rounding factor."),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::selection(
                "position",
                SelectionSpec::Static(vec![
                    ("after".to_string(), "After Amount".to_string()),
                    ("before".to_string(), "Before Amount".to_string()),
                ]),
            )
            .default("after")
            .string("Symbol Position")
            .help("Determines where the currency symbol should be placed after or before the amount."),
            FieldDef::char("currency_unit_label").string("Currency Unit").translate(true),
            FieldDef::char("currency_subunit_label")
                .string("Currency Subunit")
                .translate(true),
            FieldDef::boolean("is_current_company_currency")
                .compute("_compute_is_current_company_currency"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        let mut methods = vec![
            Method::new("create", create).create_multi(),
            Method::new("unlink", unlink),
            Method::new("write", write),
            Method::new("_toggle_group_multi_currency", _toggle_group_multi_currency).model(),
            Method::new("_activate_group_multi_currency", _activate_group_multi_currency).model(),
            Method::new("_deactivate_group_multi_currency", _deactivate_group_multi_currency).model(),
            Method::new(
                "_check_company_currency_stays_active",
                _check_company_currency_stays_active,
            )
            .constrains(&["active"]),
            Method::new("_current_rate_sql", _current_rate_sql).model(),
            Method::new("_get_rates", _get_rates),
            Method::new(
                "_compute_is_current_company_currency",
                _compute_is_current_company_currency,
            )
            .depends_context(&["company"]),
            Method::new("_compute_current_rate", _compute_current_rate)
                .depends(&["rate_ids.rate"])
                .depends_context(&["to_currency", "date", "company", "company_id"]),
            Method::new("_compute_decimal_places", _compute_decimal_places).depends(&["rounding"]),
            Method::new("amount_to_text", amount_to_text),
            Method::new("format", format),
            Method::new("round", round),
            Method::new("compare_amounts", compare_amounts),
            Method::new("is_zero", is_zero),
            Method::new("get_all_currencies", get_all_currencies)
                .model()
                .ormcache("stable", &[]),
            Method::new("_get_conversion_rate", _get_conversion_rate).model(),
            Method::new("_convert", _convert),
            Method::new("_select_companies_rates", _select_companies_rates),
        ];
        // `ResCurrency(models.CachedModel)`: the methods inherited from
        // `CachedModel` (`_cached_data`, `_fetch_field`, `exists`, `get_all`).
        methods.extend(models_cached::cached_model_methods());
        methods
    }
}

method! {
    /// `create(self, vals_list)` (res_currency.py:96, `@api.model_create_multi`).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        recs.call("_toggle_group_multi_currency", &[], &Object::new()).await?;
        Ok(res)
    }
}

method! {
    /// `unlink(self)` (res_currency.py:102).
    async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        recs.call("_toggle_group_multi_currency", &[], &Object::new()).await?;
        Ok(res)
    }
}

method! {
    /// `write(self, vals)` (res_currency.py:107).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", null)?;
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        if vals.get("active").is_some() {
            recs.call("_toggle_group_multi_currency", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

method! {
    /// `_toggle_group_multi_currency(self)` (res_currency.py:113):
    /// automatically activate group_multi_currency if there is more than 1
    /// active currency; deactivate it otherwise.
    async fn _toggle_group_multi_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let active_currency_count = recs.search_count(&v!([v!(["active", "=", true])]), None).await?;
        if active_currency_count > 1 {
            recs.call("_activate_group_multi_currency", &[], &Object::new()).await?;
        } else {
            // Python: `elif active_currency_count <= 1:`
            recs.call("_deactivate_group_multi_currency", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_activate_group_multi_currency(self)` (res_currency.py:124).
    async fn _activate_group_multi_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let group_user = recs.env().ref_("base.group_user", false).await?;
        let group_mc = recs.env().ref_("base.group_multi_currency", false).await?;
        if let (Some(group_user), Some(group_mc)) = (group_user, group_mc) {
            // recordset arguments travel as ids, the RPC convention of the
            // dynamic calls (see the status file)
            let ids = Value::from_vec(group_mc.ids().iter().map(Id::to_value).collect::<Vec<_>>());
            group_user.sudo(true).call("_apply_group", &[ids], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_deactivate_group_multi_currency(self)` (res_currency.py:131).
    async fn _deactivate_group_multi_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let group_user = recs.env().ref_("base.group_user", false).await?;
        let group_mc = recs.env().ref_("base.group_multi_currency", false).await?;
        if let (Some(group_user), Some(group_mc)) = (group_user, group_mc) {
            let ids = Value::from_vec(group_mc.ids().iter().map(Id::to_value).collect::<Vec<_>>());
            group_user.sudo(true).call("_remove_group", &[ids], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_company_currency_stays_active(self)` (res_currency.py:138,
    /// `@api.constrains('active')`).
    async fn _check_company_currency_stays_active(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let context = recs.env().context();
        let install_mode = context.get("install_mode").map_or(false, Value::is_truthy);
        let force_deactivate = context.get("force_deactivate").map_or(false, Value::is_truthy);
        if install_mode || force_deactivate {
            // install_mode : At install, when this check is run, the "active" field of a currency added to a company will
            //                still be evaluated as False, despite it's automatically set at True when added to the company.
            // force_deactivate : Allows deactivation of a currency in tests to enable non multi_currency behaviors
            return Ok(Ret::None);
        }

        let currencies = recs
            .filtered(|c| {
                Box::pin(async move { Ok(!c.get("active").await?.is_truthy()) })
            })
            .await?;
        let ids = Value::from_vec(currencies.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        if recs.model("res.company").search_count(&v!([v!(["currency_id", "in", ids])]), Some(1)).await? > 0 {
            return Err(OdooError::user(
                "This currency is set on a company and therefore cannot be deactivated.",
            ));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_current_rate_sql(self, table, currency_field)` (res_currency.py:150):
    /// the built SQL cannot travel in a `Ret`, the registered form returns its
    /// code; the Python callers pass their own `table` (a `models.TableSQL`),
    /// which cannot travel in a `Value`, so the registered form uses a fresh
    /// table of this model -- the typed helper [`current_rate_sql`] is the real
    /// entry point.
    async fn _current_rate_sql(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let currency_field: String = p.get("currency_field", String::new())?;
        p.done()?;
        let table = odoo_orm::models_search::table_of(recs)?;
        let sql = current_rate_sql(recs, &table, &currency_field).await?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }
}

/// `_current_rate_sql(self, table, currency_field)` (res_currency.py:150):
/// the typed entry point taking the caller's table.
pub async fn current_rate_sql(recs: &Records, table: &TableSQL, currency_field: &str) -> OdooResult<SQL> {
    let company = recs.env().company().await?;
    let today = date_context_today(recs, None).await?;

    let all_rates = get_rates(&recs.browse(()), &company, today).await?;
    let company_currency_id = company.recs("currency_id").await?.id()?.as_i64().unwrap_or(0);
    let company_rate = all_rates
        .iter()
        .find(|(id, _)| *id == company_currency_id)
        .map(|(_, (rate, _))| *rate)
        .unwrap_or(1.0);

    let mut sql_rate_ids = Vec::new();
    let mut sql_rate_values = Vec::new();
    for (id, (rate, _)) in &all_rates {
        if *rate != company_rate {
            sql_rate_ids.push(Value::Int(*id));
            sql_rate_values.push(Value::from(rate / company_rate));
        }
    }
    if sql_rate_ids.is_empty() {
        return Ok(SQL::new("1.0")?);
    }
    let rates_query = SQL::format(
        "(SELECT * FROM UNNEST(%s, %s) AS v(currency_id, rate))",
        [
            SqlArg::Value(Value::from_vec(sql_rate_ids)),
            SqlArg::Value(Value::from_vec(sql_rate_values)),
        ],
    )?;
    let alias = Query::make_alias(table.alias(), &format!("{currency_field}__rate"));
    table.query().add_join(
        "LEFT JOIN LATERAL",
        alias.clone(),
        Some(TableOrName::Sql(rates_query)),
        SQL::format(
            "%s = %s",
            [
                SqlArg::Sql(SQL::identifier_sub(&alias, "currency_id")?),
                SqlArg::Sql(table.get(currency_field)?),
            ],
        )?,
    )?;
    Ok(SQL::format(
        "COALESCE(%s, 1.0)",
        [SqlArg::Sql(SQL::identifier_sub(&alias, "rate")?)],
    )?)
}

method! {
    /// `_get_rates(self, company, date)` (res_currency.py:174): return a
    /// mapping between currency_id and their rate with the date of this rate.
    /// The recordset arguments travel as ids, the RPC convention of the
    /// dynamic calls; the result is the mapping as a `Value`.
    async fn _get_rates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_id: Option<i64> = p.opt("company")?;
        let date = date_of_value(p.opt("date")?.as_ref())?;
        p.done()?;
        let company = match company_id {
            Some(id) => recs.model("res.company").browse(Id::Db(id)),
            None => recs.env().company().await?,
        };
        let date = date.unwrap_or(date_context_today(recs, None).await?);
        let rates = get_rates(recs, &company, date).await?;
        Ok(Ret::Value(rates_to_value(&rates)))
    }
}

/// `_get_rates(self, company, date)` (res_currency.py:174): the typed entry
/// point -- a mapping between currency_id and their rate with the date of this
/// rate.
///
/// The mapping is keyed by currency id; the Python dict order is the query
/// order, kept by the `Vec` here.
pub async fn get_rates(
    recs: &Records,
    company: &Records,
    date: NaiveDate,
) -> OdooResult<Vec<(i64, (f64, Option<NaiveDate>))>> {
    // company = company.root_id
    let company = company.recs("root_id").await?;
    let key = format!(
        "({},{})",
        company.id()?.as_i64().unwrap_or(0),
        date.format("%Y-%m-%d")
    );
    {
        let cache = recs.env().cr().cache.lock().expect("cursor cache lock");
        if let Some(rates) = cache
            .get("res.currency.rate.values")
            .and_then(|bucket| bucket.get(&key))
            .filter(|rates| rates.is_truthy())
        {
            return rates_of_value(rates);
        }
    }

    let currency = recs.model("res.currency").sudo(true);
    let rate_model = recs.model("res.currency.rate").sudo(true);

    let domain = if recs.is_empty() {
        v!([])
    } else {
        Value::from_vec([Value::from_vec([
            Value::from("id"),
            Value::from("in"),
            Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
        ])])
    };
    let currency_query = currency._search(&Domain::new(&domain)?, 0, None, None, false, false).await?;
    let currency_id_field = currency_query.table().id()?;

    let root_company_id = company.id()?.to_value();
    let rate_domain = Value::from_vec([
        Value::from_vec([Value::from("name"), Value::from("<"), Value::Date(date)]),
        Value::from_vec([
            Value::from("company_id"),
            Value::from("in"),
            Value::Tuple(vec![null, root_company_id.clone()]),
        ]),
    ]);
    // the subquery selects the last rate before 'date' for the given currency/company
    let rate_query = rate_model
        ._search(&Domain::new(&rate_domain)?, 0, Some(1), Some("company_id.id, name DESC"), true, false)
        .await?;
    let rate_table = rate_query.table();
    rate_query.add_where(SQL::format(
        "%s = %s",
        [
            SqlArg::Sql(rate_table.get("currency_id")?),
            SqlArg::Sql(currency_id_field.clone()),
        ],
    )?)?;
    let before_rate = rate_query.subselect(&[rate_table.get("rate")?, rate_table.get("name")?])?;
    currency_query.add_join(
        "LEFT JOIN LATERAL",
        "before_rate",
        Some(TableOrName::Sql(before_rate)),
        SQL::new("TRUE")?,
    )?;

    let rate_domain_fallback = Value::from_vec([Value::from_vec([
        Value::from("company_id"),
        Value::from("in"),
        Value::Tuple(vec![null, root_company_id]),
    ])]);
    let rate_query_fallback = rate_model
        ._search(
            &Domain::new(&rate_domain_fallback)?,
            0,
            Some(1),
            Some("company_id.id, name ASC"),
            true,
            false,
        )
        .await?;
    let rate_table_fallback = rate_query_fallback.table();
    rate_query_fallback.add_where(SQL::format(
        "%s = %s",
        [
            SqlArg::Sql(rate_table_fallback.get("currency_id")?),
            SqlArg::Sql(currency_id_field),
        ],
    )?)?;
    let after_rate =
        rate_query_fallback.subselect(&[rate_table_fallback.get("rate")?, rate_table_fallback.get("name")?])?;
    currency_query.add_join(
        "LEFT JOIN LATERAL",
        "after_rate",
        Some(TableOrName::Sql(after_rate)),
        SQL::new("TRUE")?,
    )?;

    let rows = recs
        .env()
        .execute_query(&currency_query.select(&[
            SQL::identifier_sub("res_currency", "id")?,
            SQL::new("COALESCE(\"before_rate\".\"rate\", \"after_rate\".\"rate\", 1.0) AS \"rate\"")?,
            SQL::new("COALESCE(\"before_rate\".\"name\", \"after_rate\".\"name\") AS \"name\"")?,
        ])?)
        .await?;
    let mut rates = Vec::with_capacity(rows.len());
    for row in rows {
        let currency_id = row
            .first()
            .and_then(Value::as_i64)
            .ok_or_else(|| OdooError::internal("rate query returned a row without id"))?;
        // `rate or 1.0`
        let rate = row.get(1).and_then(Value::as_f64).filter(|rate| *rate != 0.0).unwrap_or(1.0);
        let rate_date = row.get(2).and_then(Value::as_date);
        rates.push((currency_id, (rate, rate_date)));
    }

    // store if querying all and return
    if recs.is_empty() {
        let mut cache = recs.env().cr().cache.lock().expect("cursor cache lock");
        let bucket = cache
            .entry("res.currency.rate.values".to_string())
            .or_insert_with(Value::object);
        if let Some(object) = bucket.as_object_mut() {
            object.insert(key, rates_to_value(&rates));
        }
    }
    Ok(rates)
}

method! {
    /// `_compute_is_current_company_currency(self)` (res_currency.py:218,
    /// `@api.depends_context('company')`).
    async fn _compute_is_current_company_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let company_currency = recs.env().company().await?.recs("currency_id").await?;
        for currency in recs.iter() {
            let is_current = currency == company_currency;
            currency.set("is_current_company_currency", Value::from(is_current)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_current_rate(self)` (res_currency.py:224,
    /// `@api.depends('rate_ids.rate')`, `@api.depends_context('to_currency',
    /// 'date', 'company', 'company_id')`).
    async fn _compute_current_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let context = recs.env().context();
        let date = date_of_value(context.get("date"))?.unwrap_or(date_context_today(recs, None).await?);
        // Python: `self.env['res.company'].browse(self.env.context.get('company_id')) or self.env.company`
        let company = match context.get("company_id").filter(|v| v.is_truthy()).and_then(Value::as_i64) {
            Some(id) => recs.model("res.company").browse(Id::Db(id)),
            None => recs.env().company().await?,
        };
        // Python: `to_currency = self.browse(self.env.context.get('to_currency')) or company.currency_id`
        let to_currency = match context.get("to_currency").filter(|v| v.is_truthy()).and_then(Value::as_i64) {
            Some(id) => recs.browse(Id::Db(id)),
            None => company.recs("currency_id").await?,
        };
        // the subquery selects the last rate before 'date' for the given currency/company
        let currency_rates =
            get_rates(&recs.union_one(&to_currency)?, &recs.env().company().await?, date).await?;
        let to_currency_id = to_currency.id()?;
        let (to_currency_rate, _) = currency_rates
            .iter()
            .find(|(id, _)| to_currency_id.as_i64().is_some_and(|db_id| id == &db_id))
            .map(|(_, rates)| rates)
            .ok_or_else(|| OdooError::internal("no rate found for the target currency"))?;
        for currency in recs.iter() {
            let id = currency.id()?;
            let (currency_rate, rate_date) = currency_rates
                .iter()
                .find(|(key, _)| id.as_i64().is_some_and(|db_id| key == &db_id))
                .map(|(_, rates)| rates)
                .ok_or_else(|| {
                    OdooError::internal(format!("no rate found for currency {}", id.to_value().py_repr()))
                })?;
            currency.set("rate", Value::from(currency_rate / to_currency_rate)).await?;
            currency.set("inverse_rate", Value::from(1.0 / (currency_rate / to_currency_rate))).await?;
            currency
                .set(
                    "rate_date",
                    match rate_date {
                        Some(date) => Value::Date(*date),
                        None => null,
                    },
                )
                .await?;
            let company_currency = company.recs("currency_id").await?;
            if currency != company_currency {
                let to_currency_name = to_currency.get("name").await?.to_string();
                let currency_name = currency.get("name").await?.to_string();
                currency
                    .set(
                        "rate_string",
                        Value::from(format!("1 {to_currency_name} = {:.6} {currency_name}", currency_rate / to_currency_rate)),
                    )
                    .await?;
            } else {
                currency.set("rate_string", v!("")).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_decimal_places(self)` (res_currency.py:242,
    /// `@api.depends('rounding')`).
    async fn _compute_decimal_places(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for currency in recs.iter() {
            let rounding = currency.get("rounding").await?.as_f64().unwrap_or(0.0);
            let decimal_places = if 0.0 < rounding && rounding < 1.0 {
                decimal_places_of_rounding(rounding)
            } else {
                0
            };
            currency.set("decimal_places", Value::from(decimal_places)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `amount_to_text(self, amount)` (res_currency.py:250).
    async fn amount_to_text(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount: f64 = p.get("amount", 0.0)?;
        p.done()?;
        recs.ensure_one()?;

        // Python: `if num2words is None:` -- the library is not available in
        // the port, the helpers below carry the same `todo!()` and the words
        // generation stays unavailable (see the status file).
        logger().warning("The library 'num2words' is missing, cannot render textual amounts.");

        let decimal_places = recs.get("decimal_places").await?.as_i64().unwrap_or(0) as usize;
        let formatted = format!("{amount:.decimal_places$}");
        let (integral, fractional) = match formatted.split_once('.') {
            Some((integral, fractional)) => (integral, fractional),
            None => (formatted.as_str(), ""),
        };
        let integer_value: i64 = integral
            .parse()
            .map_err(|_| OdooError::internal(format!("invalid integer part {integral:?}")))?;
        let lang = res_lang::lang_data_for_env(recs).await?;
        let lang = lang.get("iso_code").and_then(Value::as_str).unwrap_or("").to_string();
        let currency_code = recs.get("name").await?.to_string();
        let currency_unit_label = recs.get("currency_unit_label").await?.to_string();
        let currency_subunit_label = recs.get("currency_subunit_label").await?.to_string();

        let (integral_amount, currency_unit) =
            _num2words_currency_amount(integer_value, &lang, &currency_code, false, currency_unit_label);
        if recs.call("is_zero", &[v!(amount - integer_value as f64)], &Object::new()).await?.into_value()?.is_truthy() {
            return Ok(Ret::Value(Value::from(format!("{integral_amount} {currency_unit}"))));
        }
        let fractional_value: i64 = fractional
            .parse()
            .unwrap_or(0); // Python: `int(fractional or 0)`
        let (fractional_amount, currency_subunit) =
            _num2words_currency_amount(fractional_value, &lang, &currency_code, true, currency_subunit_label);
        Ok(Ret::Value(Value::from(format!(
            "{integral_amount} {currency_unit} and {fractional_amount} {currency_subunit}"
        ))))
    }
}

method! {
    /// `format(self, amount)` (res_currency.py:278): return ``amount``
    /// formatted according to ``self``'s rounding rules, symbols and
    /// positions.
    ///
    /// Also take care of removing the minus sign when 0.0 is negative.
    async fn format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount: f64 = p.get("amount", 0.0)?;
        p.done()?;
        recs.ensure_one()?;
        let lang = lang_info_for_env(recs).await?;
        let currency = currency_info_of(recs).await?;
        // tools.format_amount(self.env, amount + 0.0, self)
        Ok(Ret::Value(Value::from(odoo_tools::misc::format_amount(
            &lang,
            amount + 0.0,
            &currency,
            true,
        )?)))
    }
}

method! {
    /// `round(self, amount)` (res_currency.py:289): return ``amount`` rounded
    /// according to ``self``'s rounding rules.
    async fn round(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount: f64 = p.get("amount", 0.0)?;
        p.done()?;
        recs.ensure_one()?;
        let rounding = recs.get("rounding").await?.as_f64().unwrap_or(0.0);
        Ok(Ret::Value(Value::from(round_by_rounding(amount, rounding)?)))
    }
}

method! {
    /// `compare_amounts(self, amount1, amount2)` (res_currency.py:298):
    /// compare ``amount1`` and ``amount2`` after rounding them according to
    /// the given currency's precision. An amount is considered lower/greater
    /// than another amount if their rounded value is different. This is not
    /// the same as having a non-zero difference!
    ///
    /// For example 1.432 and 1.431 are equal at 2 digits precision, so this
    /// method would return 0. However 0.006 and 0.002 are considered different
    /// (returns 1) because they respectively round to 0.01 and 0.0, even
    /// though 0.006-0.002 = 0.004 which would be considered zero at 2 digits
    /// precision.
    ///
    /// Returns (resp.) -1, 0 or 1, if ``amount1`` is (resp.) lower than, equal
    /// to, or greater than ``amount2``, according to ``currency``'s rounding.
    async fn compare_amounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount1: f64 = p.get("amount1", 0.0)?;
        let amount2: f64 = p.get("amount2", 0.0)?;
        p.done()?;
        recs.ensure_one()?;
        let rounding = recs.get("rounding").await?.as_f64().unwrap_or(0.0);
        Ok(Ret::Value(Value::from(float_compare(
            amount1,
            amount2,
            None,
            Some(rounding),
        )?)))
    }
}

method! {
    /// `is_zero(self, amount)` (res_currency.py:321): returns true if
    /// ``amount`` is small enough to be treated as zero according to current
    /// currency's rounding rules.
    ///
    /// Warning: ``is_zero(amount1-amount2)`` is not always equivalent to
    /// ``compare_amounts(amount1,amount2) == 0``, as the former will round
    /// after computing the difference, while the latter will round before,
    /// giving different results for e.g. 0.006 and 0.002 at 2 digits
    /// precision.
    async fn is_zero(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount: f64 = p.get("amount", 0.0)?;
        p.done()?;
        recs.ensure_one()?;
        let rounding = recs.get("rounding").await?.as_f64().unwrap_or(0.0);
        Ok(Ret::Value(Value::from(float_is_zero(amount, None, Some(rounding))?)))
    }
}

method! {
    /// `get_all_currencies(self)` (res_currency.py:337, `@api.model`,
    /// `@api.ormcache(cache='stable')`): info for all active currencies.
    ///
    /// Python returns a `frozendict` keyed by the currency id; the port keys
    /// the `Value::Object` by the id written as a string (JSON object keys).
    async fn get_all_currencies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let currencies = models_cached::get_all(&recs.sudo(true)).await?;
        let mut result = Object::new();
        for c in currencies.iter() {
            if !c.get("active").await?.is_truthy() {
                continue;
            }
            let name = c.get("name").await?;
            let symbol = c.get("symbol").await?;
            let position = c.get("position").await?;
            let decimal_places = c.get("decimal_places").await?;
            let id = c.id()?.to_value().to_string();
            result.insert(
                id,
                v!({"name": name, "symbol": symbol, "position": position, "digits": v!([69, decimal_places])}),
            );
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_conversion_rate(self, from_currency, to_currency, company=None,
    /// date=None)` (res_currency.py:347): the recordset arguments travel as
    /// ids, the RPC convention of the dynamic calls; the typed helper
    /// [`get_conversion_rate`] takes the recordsets.
    async fn _get_conversion_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let from_currency_id: Option<i64> = p.opt("from_currency")?;
        let to_currency_id: Option<i64> = p.opt("to_currency")?;
        let company_id: Option<i64> = p.opt("company")?;
        let date = date_of_value(p.opt("date")?.as_ref())?;
        p.done()?;
        let from_currency = match from_currency_id {
            Some(id) => recs.browse(Id::Db(id)),
            None => recs.browse(()),
        };
        let to_currency = match to_currency_id {
            Some(id) => recs.browse(Id::Db(id)),
            None => recs.browse(()),
        };
        let company = match company_id {
            Some(id) => Some(recs.model("res.company").browse(Id::Db(id))),
            None => None,
        };
        let rate = get_conversion_rate(recs, &from_currency, &to_currency, company.as_ref(), date).await?;
        Ok(Ret::Value(rate))
    }
}

/// `_get_conversion_rate(self, from_currency, to_currency, company=None,
/// date=None)` (res_currency.py:347): the typed entry point.
pub async fn get_conversion_rate(
    recs: &Records,
    from_currency: &Records,
    to_currency: &Records,
    company: Option<&Records>,
    date: Option<NaiveDate>,
) -> OdooResult<Value> {
    if from_currency == to_currency {
        return Ok(v!(1));
    }
    // rates only ever live on the root company (see _get_rates / rate's
    // _check_company_id), so for branches always resolve against the root
    let company = match company {
        Some(c) if !c.is_empty() => c.clone(),
        _ => recs.env().company().await?,
    };
    let company = company.recs("root_id").await?;
    let company_ids = recs.env().user().call("_get_company_ids", &[], &Object::new()).await?;
    let Ret::Value(company_ids) = company_ids else {
        return Err(OdooError::internal("_get_company_ids did not return a value"));
    };
    let user_companies = recs
        .model("res.company")
        .browse(company_ids.to_ids().unwrap_or_default());
    let user_company_roots = user_companies.recs("root_id").await?;
    let from_currency = if user_company_roots.contains(&company)? {
        from_currency.sudo(true)
    } else {
        from_currency.clone()
    };
    let date = date.unwrap_or(date_context_today(recs, None).await?);
    Ok(from_currency
        .with_company(&company)
        .await?
        .with_context(vals! {
            "to_currency": to_currency.id()?.to_value(),
            "date": date.format("%Y-%m-%d").to_string(),
        })
        .get("inverse_rate")
        .await?)
}

method! {
    /// `_convert(self, from_amount, to_currency, company=None, date=None,
    /// round=True)` (res_currency.py:359): returns the converted amount of
    /// ``from_amount`` from the currency ``self`` to the currency
    /// ``to_currency`` for the given ``date`` and company.
    ///
    /// The `to_currency` / `company` recordset arguments travel as ids, the
    /// RPC convention of the dynamic calls.
    async fn _convert(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let from_amount: f64 = p.get("from_amount", 0.0)?;
        let to_currency_id: Option<i64> = p.opt("to_currency")?;
        let company_id: Option<i64> = p.opt("company")?;
        let date = date_of_value(p.opt("date")?.as_ref())?;
        let round: bool = p.get("round", true)?;
        p.done()?;

        // Python: `self, to_currency = self or to_currency, to_currency or self`
        let to_currency = match to_currency_id {
            Some(id) => recs.browse(Id::Db(id)),
            None => recs.clone(),
        };
        let from_currency = if recs.is_empty() { to_currency.clone() } else { recs.clone() };
        if from_currency.is_empty() {
            return Err(OdooError::internal("convert amount from unknown currency"));
        }
        if to_currency.is_empty() {
            return Err(OdooError::internal("convert amount to unknown currency"));
        }
        // apply conversion rate
        let to_amount = if from_amount != 0.0 {
            let company = company_id.map(|id| recs.model("res.company").browse(Id::Db(id)));
            let rate = get_conversion_rate(recs, &from_currency, &to_currency, company.as_ref(), date).await?;
            from_amount * rate.to_f64().ok_or_else(|| OdooError::internal("invalid conversion rate"))?
        } else {
            return Ok(Ret::Value(v!(0.0)));
        };

        // apply rounding
        if round {
            match to_currency.call("round", &[v!(to_amount)], &Object::new()).await? {
                Ret::Value(value) => Ok(Ret::Value(value)),
                _ => Err(OdooError::internal("currency.round() did not return a value")),
            }
        } else {
            Ok(Ret::Value(Value::from(to_amount)))
        }
    }
}

method! {
    /// `_select_companies_rates(self)` (res_currency.py:379): the SQL cannot
    /// travel in a `Ret`, the registered form returns its code; the typed
    /// helper [`select_companies_rates`] returns the `SQL`.
    async fn _select_companies_rates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.flush_model(None).await?;
        let sql = select_companies_rates()?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }
}

/// `_select_companies_rates(self)` (res_currency.py:379): the typed entry
/// point.
pub fn select_companies_rates() -> OdooResult<SQL> {
    Ok(SQL::new(
        r#"
            SELECT
                r.currency_id,
                COALESCE(r.company_id, c.id) as company_id,
                r.rate,
                r.name AS date_start,
                (SELECT name FROM res_currency_rate r2
                 WHERE r2.name > r.name AND
                       r2.currency_id = r.currency_id AND
                       (r2.company_id is null or r2.company_id = c.id)
                 ORDER BY r2.name ASC
                 LIMIT 1) AS date_end
            FROM res_currency_rate r
            JOIN res_company c ON (r.company_id is null or r.company_id = c.id)
        "#,
    )?)
}

/// The `CurrencyInfo` of a `res.currency` record, for
/// `odoo_tools::misc::format_amount` (`tools.format_amount(self.env, amount,
/// self)`).
async fn currency_info_of(recs: &Records) -> OdooResult<odoo_tools::misc::CurrencyInfo> {
    let symbol = recs.get("symbol").await?;
    let symbol = symbol.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let position = recs.get("position").await?.to_string();
    let decimal_places = recs.get("decimal_places").await?.as_i64().unwrap_or(0) as i32;
    Ok(odoo_tools::misc::CurrencyInfo { symbol, position, decimal_places })
}

// ---------------------------------------------------------------------------
// ResCurrencyRate (res_currency.py:399-549).
// ---------------------------------------------------------------------------

/// `ResCurrencyRate(models.Model)`: `_name = 'res.currency.rate'`.
pub struct ResCurrencyRate;

impl ModelDef for ResCurrencyRate {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.currency.rate")
            .description("Currency Rate")
            .order("name desc, id")
            // `_currency_rate_check` (res_currency.py:441). The two
            // `models.UniqueIndex` of the Python file have no counterpart in
            // `ModelMeta` (see the status file).
            .sql_constraint(SqlConstraint::new(
                "currency_rate_check",
                "CHECK (rate>0)",
                "The currency rate must be strictly positive.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::date("name")
                .string("Date")
                .required(true)
                .index(true)
                .default("_default_name"),
            FieldDef::float("rate")
                .digits(false)
                .aggregator("avg")
                .help("Exchange rate expressed as reference-currency units per 1 unit of this currency")
                .string("Technical Rate"),
            FieldDef::float("company_rate")
                .digits(false)
                .compute("_compute_company_rate")
                .inverse("_inverse_company_rate")
                .aggregator("avg")
                .help("Value of 1 unit of this currency in the company currency"),
            FieldDef::float("inverse_company_rate")
                .digits(false)
                .compute("_compute_inverse_company_rate")
                .inverse("_inverse_inverse_company_rate")
                .aggregator("avg")
                .help("Exchange rate from the company currency to this currency"),
            FieldDef::many2one("currency_id", "res.currency")
                .string("Currency")
                .readonly(true)
                .required(true)
                .index(true)
                .ondelete("cascade"),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default("_default_company_id"),
            FieldDef::many2one("company_currency_id", "res.currency")
                .string("Company Currency")
                .compute("_compute_company_currency_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // Python: `_check_company_domain = models.check_company_domain_parent_of`
            Method::new("_check_company_domain", _check_company_domain),
            Method::new("_sanitize_vals", _sanitize_vals),
            Method::new("write", write_rate),
            Method::new("create", create_rate).create_multi(),
            Method::new("_invalidate_rates", _invalidate_rates).ondelete(false),
            Method::new("_get_latest_rate", _get_latest_rate),
            Method::new("_get_last_rates_for_companies", _get_last_rates_for_companies),
            Method::new("_compute_company_rate", _compute_company_rate)
                .depends(&["rate", "name", "currency_id", "company_id", "currency_id.rate_ids.rate"])
                .depends_context(&["company"]),
            Method::new("_inverse_company_rate", _inverse_company_rate).onchange(&["company_rate"]),
            Method::new("_compute_inverse_company_rate", _compute_inverse_company_rate)
                .depends(&["company_rate"]),
            Method::new("_compute_company_currency_id", _compute_company_currency_id)
                .depends(&["company_id"])
                .depends_context(&["company"]),
            Method::new("_inverse_inverse_company_rate", _inverse_inverse_company_rate)
                .onchange(&["inverse_company_rate"]),
            Method::new("_onchange_rate_warning", _onchange_rate_warning).onchange(&["company_rate"]),
            Method::new("_check_company_id", _check_company_id).constrains(&["company_id"]),
            Method::new("_search_display_name", _search_display_name).model(),
        ]
    }
}

method! {
    /// `default=fields.Date.context_today` of `name` (res_currency.py:407).
    async fn _default_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::Date(date_context_today(recs, None).await?)))
    }
}

method! {
    /// `default=lambda self: self.env.company.root_id` of `company_id`
    /// (res_currency.py:430).
    async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let root = recs.env().company().await?.recs("root_id").await?;
        Ok(Ret::Value(root.id()?.to_value()))
    }
}

method! {
    /// `_check_company_domain = models.check_company_domain_parent_of`
    /// (res_currency.py:404): the shared helper is registered as the
    /// implementation.
    async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", null)?;
        p.done()?;
        Ok(Ret::Value(
            odoo_orm::models_company::check_company_domain_parent_of(recs, &companies).await?,
        ))
    }
}

/// `_sanitize_vals(self, vals)` (res_currency.py:446): drop the redundant
/// rate forms, most specific first (in place, like the Python `del`).
fn sanitize_vals(vals: &mut Object) {
    if vals.contains_key("inverse_company_rate")
        && (vals.contains_key("company_rate") || vals.contains_key("rate"))
    {
        vals.shift_remove("inverse_company_rate");
    }
    if vals.contains_key("company_rate") && vals.contains_key("rate") {
        vals.shift_remove("company_rate");
    }
}

method! {
    /// `_sanitize_vals(self, vals)` (res_currency.py:446).
    async fn _sanitize_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", null)?;
        p.done()?;
        let mut vals = vals
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_sanitize_vals() expects a dict of values"))?;
        sanitize_vals(&mut vals);
        Ok(Ret::Value(Value::Object(vals)))
    }
}

method! {
    /// `write(self, vals)` (res_currency_rate, res_currency.py:453).
    async fn write_rate(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", null)?;
        p.done()?;
        recs.call("_invalidate_rates", &[], &Object::new()).await?;
        let mut vals = vals
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("write() expects a dict of values"))?;
        sanitize_vals(&mut vals);
        // Python: `super().write(self._sanitize_vals(vals))`
        cx.call_super(recs, &[Value::Object(vals)], &Object::new()).await
    }
}

method! {
    /// `create(self, vals_list)` (res_currency_rate, res_currency.py:457,
    /// `@api.model_create_multi`).
    async fn create_rate(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        recs.call("_invalidate_rates", &[], &Object::new()).await?;
        let mut sanitized = Vec::with_capacity(vals_list.len());
        for vals in vals_list {
            let mut vals = vals
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("create() expects a list of dicts of values"))?;
            sanitize_vals(&mut vals);
            sanitized.push(Value::Object(vals));
        }
        // Python: `super().create([self._sanitize_vals(vals) for vals in vals_list])`
        cx.call_super(recs, &[Value::from_vec(sanitized)], &Object::new()).await
    }
}

method! {
    /// `_invalidate_rates(self)` (res_currency.py:462,
    /// `@api.ondelete(at_uninstall=False)`).
    async fn _invalidate_rates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.env.cr.cache.pop('res.currency.rate.values', None)`
        recs.env()
            .cr()
            .cache
            .lock()
            .expect("cursor cache lock")
            .remove("res.currency.rate.values");
        recs.model("res.currency").invalidate_model(Some(&["inverse_rate"]), true).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_latest_rate(self)` (res_currency_rate, res_currency.py:467);
    /// the typed helper [`get_latest_rate`] does the work.
    async fn _get_latest_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(get_latest_rate(recs).await?))
    }
}

/// `_get_latest_rate(self)` (res_currency.py:467): the typed entry point --
/// make sure 'name' is defined when creating a new rate.
pub async fn get_latest_rate(recs: &Records) -> OdooResult<Records> {
    recs.ensure_one()?;
    let name = recs.get("name").await?;
    if !name.is_truthy() {
        return Err(OdooError::user("The name for the current rate is empty.\nPlease set it."));
    }
    let currency_id = recs.recs("currency_id").await?;
    let rate_ids = currency_id.recs("rate_ids").await?.sudo(true);
    let own_company = recs.recs("company_id").await?;
    let root_company = recs.env().company().await?.recs("root_id").await?;
    // Python: `x.company_id in (self.company_id or self.env.company.root_id)`
    let target_company = if own_company.is_empty() { root_company } else { own_company };
    let threshold = name.as_date();
    let filtered = rate_ids
        .filtered(|x| {
            let target_company = target_company.clone();
            let threshold = threshold;
            Box::pin(async move {
                if !x.get("rate").await?.is_truthy() {
                    return Ok(false);
                }
                let company = x.recs("company_id").await?;
                let company_ok = company.is_empty() || company == target_company;
                // Python: `x.name < (self.name or fields.Date.context_today(self))`
                let before = match (x.get("name").await?.as_date(), threshold) {
                    (Some(x_name), Some(threshold)) => x_name < threshold,
                    _ => false,
                };
                Ok(company_ok && before)
            })
        })
        .await?;
    let sorted = filtered.sorted(Some("name"), false).await?;
    if sorted.is_empty() {
        return Ok(sorted);
    }
    sorted.at(-1)
}

method! {
    /// `_get_last_rates_for_companies(self, companies)` (res_currency.py:477);
    /// the typed helper [`get_last_rates_for_companies`] does the work, the
    /// registered form takes the company ids.
    async fn _get_last_rates_for_companies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_ids: Vec<i64> = p.get("companies", Vec::new())?;
        p.done()?;
        let companies = recs.model("res.company").browse(company_ids);
        let rates = get_last_rates_for_companies(recs, &companies).await?;
        let mut result = Object::new();
        for (id, rate) in rates {
            result.insert(id.to_value().to_string(), Value::from(rate));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// `_get_last_rates_for_companies(self, companies)` (res_currency.py:477):
/// the typed entry point -- the latest rate of the company currency per
/// company, `1` when there is none.
pub async fn get_last_rates_for_companies(
    _recs: &Records,
    companies: &Records,
) -> OdooResult<Vec<(Id, f64)>> {
    let mut rates = Vec::with_capacity(companies.len());
    for company in companies.iter() {
        let currency = company.sudo(true).recs("currency_id").await?;
        let rate_ids = currency.recs("rate_ids").await?;
        let company_clone = company.clone();
        let filtered = rate_ids
            .filtered(|x| {
                let company = company_clone.clone();
                Box::pin(async move {
                    if !x.get("rate").await?.is_truthy() {
                        return Ok(false);
                    }
                    let x_company = x.recs("company_id").await?;
                    Ok(x_company == company || x_company.is_empty())
                })
            })
            .await?;
        let sorted = filtered.sorted(Some("name"), false).await?;
        let last = if sorted.is_empty() { None } else { Some(sorted.at(-1)?) };
        // Python: `...sorted('name')[-1:].rate or 1`
        let rate = match &last {
            Some(last) => {
                let value = last.get("rate").await?;
                if value.is_truthy() { value.to_f64().unwrap_or(1.0) } else { 1.0 }
            }
            None => 1.0,
        };
        rates.push((company.id()?, rate));
    }
    Ok(rates)
}

method! {
    /// `_compute_company_rate(self)` (res_currency_rate, res_currency.py:487,
    /// `@api.depends(...)`, `@api.depends_context('company')`).
    async fn _compute_company_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env_company_root = recs.env().company().await?.recs("root_id").await?;
        // Python: `self.company_id | self.env.company.root_id`
        let companies = recs.recs("company_id").await?.union_one(&env_company_root)?;
        let last_rate = get_last_rates_for_companies(recs, &companies).await?;
        for currency_rate in recs.iter() {
            let own_company = currency_rate.recs("company_id").await?;
            let company = if own_company.is_empty() { env_company_root.clone() } else { own_company };
            let company_id = company.id()?;
            // Python: `(currency_rate.rate or currency_rate._get_latest_rate().rate or 1.0)`
            let rate = currency_rate.get("rate").await?;
            let numerator = if rate.is_truthy() {
                rate
            } else {
                let latest = get_latest_rate(&currency_rate).await?;
                let latest_rate = if latest.is_empty() { null } else { latest.get("rate").await? };
                if latest_rate.is_truthy() { latest_rate } else { v!(1.0) }
            };
            let denominator = last_rate
                .iter()
                .find(|(id, _)| *id == company_id)
                .map(|(_, rate)| *rate)
                .ok_or_else(|| {
                    OdooError::internal(format!(
                        "no last rate for company {}",
                        company_id.to_value().py_repr()
                    ))
                })?;
            currency_rate
                .set(
                    "company_rate",
                    Value::from(
                        numerator
                            .to_f64()
                            .ok_or_else(|| OdooError::internal("invalid rate value"))?
                            / denominator,
                    ),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_company_rate(self)` (res_currency_rate, res_currency.py:494,
    /// `@api.onchange('company_rate')`).
    async fn _inverse_company_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env_company_root = recs.env().company().await?.recs("root_id").await?;
        let companies = recs.recs("company_id").await?.union_one(&env_company_root)?;
        let last_rate = get_last_rates_for_companies(recs, &companies).await?;
        for currency_rate in recs.iter() {
            let own_company = currency_rate.recs("company_id").await?;
            let company = if own_company.is_empty() { env_company_root.clone() } else { own_company };
            let company_id = company.id()?;
            let company_rate = currency_rate
                .get("company_rate")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("invalid company_rate value"))?;
            let denominator = last_rate
                .iter()
                .find(|(id, _)| *id == company_id)
                .map(|(_, rate)| *rate)
                .ok_or_else(|| {
                    OdooError::internal(format!(
                        "no last rate for company {}",
                        company_id.to_value().py_repr()
                    ))
                })?;
            currency_rate.set("rate", Value::from(company_rate * denominator)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_inverse_company_rate(self)` (res_currency_rate,
    /// res_currency.py:501, `@api.depends('company_rate')`).
    async fn _compute_inverse_company_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for currency_rate in recs.iter() {
            let company_rate = currency_rate.get("company_rate").await?;
            if !company_rate.is_truthy() {
                currency_rate.set("company_rate", v!(1.0)).await?;
            }
            let company_rate = currency_rate
                .get("company_rate")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("invalid company_rate value"))?;
            currency_rate
                .set("inverse_company_rate", Value::from(1.0 / company_rate))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_company_currency_id(self)` (res_currency_rate,
    /// res_currency.py:509, `@api.depends('company_id')`,
    /// `@api.depends_context('company')`).
    async fn _compute_company_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env_company_root = recs.env().company().await?.recs("root_id").await?;
        for currency_rate in recs.iter() {
            let own_company = currency_rate.recs("company_id").await?;
            let company = if own_company.is_empty() { env_company_root.clone() } else { own_company };
            let currency = company.recs("currency_id").await?;
            currency_rate
                .set("company_currency_id", currency.id()?.to_value())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_inverse_company_rate(self)` (res_currency_rate,
    /// res_currency.py:514, `@api.onchange('inverse_company_rate')`).
    async fn _inverse_inverse_company_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for currency_rate in recs.iter() {
            let inverse_company_rate = currency_rate.get("inverse_company_rate").await?;
            if !inverse_company_rate.is_truthy() {
                currency_rate.set("inverse_company_rate", v!(1.0)).await?;
            }
            let inverse_company_rate = currency_rate
                .get("inverse_company_rate")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("invalid inverse_company_rate value"))?;
            currency_rate
                .set("company_rate", Value::from(1.0 / inverse_company_rate))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_rate_warning(self)` (res_currency_rate, res_currency.py:521,
    /// `@api.onchange('company_rate')`).
    async fn _onchange_rate_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let latest_rate = get_latest_rate(recs).await?;
        if !latest_rate.is_empty() {
            let latest = latest_rate
                .get("rate")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("invalid latest rate value"))?;
            let rate = recs
                .get("rate")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("invalid rate value"))?;
            let diff = (latest - rate) / latest;
            if diff.abs() > 0.2 {
                let currency_name = recs.recs("currency_id").await?.get("name").await?.to_string();
                return Ok(Ret::Value(v!({
                    "warning": v!({
                        "title": format!("Warning for {currency_name}"),
                        "message": "The new rate is quite far from the previous rate.\nIncorrect currency rates may cause critical problems, make sure the rate is correct!",
                    })
                })));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_company_id(self)` (res_currency_rate, res_currency.py:537,
    /// `@api.constrains('company_id')`).
    async fn _check_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rate in recs.iter() {
            // Python: `if rate.company_id.sudo().parent_id:`
            let parent = rate.recs("company_id").await?.sudo(true).recs("parent_id").await?;
            if !parent.is_empty() {
                return Err(OdooError::validation(
                    "Currency rates should only be created for main companies",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_display_name(self, operator, value)` (res_currency_rate,
    /// res_currency.py:543): parse the date values before searching.
    async fn _search_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        let lang = lang_info_for_env(recs).await?;
        let parse = |value: &Value| -> OdooResult<Value> {
            let Some(text) = value.as_str() else {
                return Err(OdooError::internal(format!(
                    "expected a string date, got {}",
                    value.py_repr()
                )));
            };
            Ok(odoo_tools::misc::parse_date(text, &lang))
        };
        // Python: `isinstance(value, Iterable) and not isinstance(value, str)`
        let value = match &value {
            Value::Array(items) => {
                let parsed = items.iter().map(parse).collect::<OdooResult<Vec<_>>>()?;
                Value::from_vec(parsed)
            }
            other => parse(other)?,
        };
        cx.call_super(recs, &[Value::from(operator), value], &Object::new()).await
    }
}

// ---------------------------------------------------------------------------
// defs(): the classes of this unit file and of `res_lang.py`.
// ---------------------------------------------------------------------------

/// The model classes of this unit, in the order of the Python files.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    // The `_cached_data_domain` / `_cached_data_fields` class attributes of
    // the two `CachedModel` subclasses (res_currency.py:58-62, res_lang.py:88-92).
    models_cached::set_cached_spec(
        "res.currency",
        CachedSpec {
            cached_data_domain: v!([v!(["active", "=", true])]),
            cached_data_fields: vec![
                "name".to_string(),
                "symbol".to_string(),
                "position".to_string(),
                "decimal_places".to_string(),
                "active".to_string(),
                "rounding".to_string(),
                "full_name".to_string(),
                "iso_numeric".to_string(),
                "currency_unit_label".to_string(),
                "currency_subunit_label".to_string(),
            ],
        },
    );
    models_cached::set_cached_spec(
        "res.lang",
        CachedSpec {
            cached_data_domain: v!([v!(["active", "=", true])]),
            cached_data_fields: vec![
                "name".to_string(),
                "code".to_string(),
                "iso_code".to_string(),
                "url_code".to_string(),
                "active".to_string(),
                "direction".to_string(),
                "date_format".to_string(),
                "time_format".to_string(),
                "week_start".to_string(),
                "grouping".to_string(),
                "decimal_point".to_string(),
                "thousands_sep".to_string(),
                "flag_image_url".to_string(),
            ],
        },
    );
    vec![Arc::new(ResCurrency), Arc::new(ResCurrencyRate), Arc::new(res_lang::ResLang)]
}

// ---------------------------------------------------------------------------
// `Ret::into_value` helper (used by `amount_to_text`).
// ---------------------------------------------------------------------------

/// The `Ret` as a `Value` (an `internal` error for the other shapes).
trait RetExt {
    fn into_value(self) -> OdooResult<Value>;
}

impl RetExt for Ret {
    fn into_value(self) -> OdooResult<Value> {
        match self {
            Ret::Value(value) => Ok(value),
            Ret::None => Ok(null),
            Ret::Records(_) => Err(OdooError::internal("expected a value, got a recordset")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::method::MethodCtx;
    use odoo_orm::model_class::MethodChain;

    /// A minimal executor for the async tests: the awaited futures never park
    /// (no I/O involved), so a busy poll loop drives them (`tokio` is not a
    /// dependency of the unit scratch crate; the real addon crate builds its
    /// tests with `#[tokio::test]`, see the status file).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        let mut future = Box::pin(future);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        loop {
            match future.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(output) => return output,
                std::task::Poll::Pending => std::hint::spin_loop(),
            }
        }
    }

    /// `decimal_places_of_rounding` mirrors
    /// `int(math.ceil(math.log10(1/rounding)))` (res_currency.py:246); the
    /// `_compute_decimal_places` method only applies it when
    /// `0 < rounding < 1`.
    #[test]
    fn test_decimal_places_of_rounding() {
        assert_eq!(decimal_places_of_rounding(0.01), 2);
        assert_eq!(decimal_places_of_rounding(0.001), 3);
        assert_eq!(decimal_places_of_rounding(1e-6), 6);
        assert_eq!(decimal_places_of_rounding(0.05), 2);
        assert_eq!(decimal_places_of_rounding(1.0), 0);
        assert_eq!(decimal_places_of_rounding(5.0), 0);
        // the raw formula: `ceil(log10(1/1000))` is -3, the compute method's
        // `0 < rounding < 1` guard keeps 0 there
        assert_eq!(decimal_places_of_rounding(1000.0), -3);
    }

    /// A minimal registry with a `res.currency` class holding `rounding`, to
    /// call the rounding methods without a database (the values are seeded in
    /// the cache, like `browse()` on a fetched record).
    fn currency_recordset(rounding: f64) -> (Arc<MethodChain>, Records) {
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        class.fields.insert("id".to_string(), FieldDef::id());
        class.fields.insert("name".to_string(), FieldDef::char("name"));
        class.fields.insert("rounding".to_string(), FieldDef::float("rounding"));
        class.fields.insert("active".to_string(), FieldDef::boolean("active"));
        registry.set_model("res.currency", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = env.model("res.currency").browse(vec![Id::Db(1)]);
        block_on(async {
            recs.clone()
                .update_cache(vals! {"rounding": rounding}, false)
                .await
                .expect("seed the rounding in the cache");
        });
        let chain = Arc::new(MethodChain::from_methods(vec![Method::new("round", round)]));
        (chain, recs)
    }

    fn call_round(recs: &Records, chain: &Arc<MethodChain>, amount: f64) -> f64 {
        let func = chain.get(0).expect("non-empty chain").func;
        block_on(async {
            let mut cx = MethodCtx::new(Arc::clone(chain), 0);
            let ret = func(recs, &[v!(amount)], &Object::new(), &mut cx).await.unwrap();
            match ret {
                Ret::Value(value) => value.as_f64().expect("a float"),
                _ => panic!("expected a value"),
            }
        })
    }

    /// `round(amount)` = `tools.float_round(amount,
    /// precision_rounding=self.rounding)` (res_currency.py:289); the
    /// docstring examples of `compare_amounts` (res_currency.py:298) and
    /// `is_zero` (res_currency.py:321) at 2 digits precision.
    #[test]
    fn test_round_compare_and_is_zero() {
        let (chain, recs) = currency_recordset(0.01);

        // float_round through the currency rounding factor
        assert_eq!(call_round(&recs, &chain, 2.675), 2.68);
        assert_eq!(call_round(&recs, &chain, 2.6749999), 2.67);
        assert_eq!(call_round(&recs, &chain, 1.005), 1.01);
        assert_eq!(call_round(&recs, &chain, 0.0), 0.0);
        assert_eq!(call_round(&recs, &chain, -2.5), -2.5);

        // compare_amounts: 1.432 and 1.431 are equal at 2 digits precision
        let compare_chain = Arc::new(MethodChain::from_methods(vec![Method::new(
            "compare_amounts",
            compare_amounts,
        )]));
        let func = compare_chain.get(0).unwrap().func;
        block_on(async {
            let mut cx = MethodCtx::new(Arc::clone(&compare_chain), 0);
            let ret = func(&recs, &[v!(1.432), v!(1.431)], &Object::new(), &mut cx)
                .await
                .unwrap();
            assert_eq!(ret.into_value().unwrap().as_i64(), Some(0));
            // 0.006 and 0.002 are considered different (returns 1)
            let mut cx = MethodCtx::new(Arc::clone(&compare_chain), 0);
            let ret = func(&recs, &[v!(0.006), v!(0.002)], &Object::new(), &mut cx)
                .await
                .unwrap();
            assert_eq!(ret.into_value().unwrap().as_i64(), Some(1));
            let mut cx = MethodCtx::new(Arc::clone(&compare_chain), 0);
            let ret = func(&recs, &[v!(1.431), v!(1.432)], &Object::new(), &mut cx)
                .await
                .unwrap();
            // symmetric: both round onto the same 2-digits value
            assert_eq!(ret.into_value().unwrap().as_i64(), Some(0));
        });

        // is_zero: 0.001 is zero at 2 digits, 0.01 is not
        let is_zero_chain = Arc::new(MethodChain::from_methods(vec![Method::new("is_zero", is_zero)]));
        let func = is_zero_chain.get(0).unwrap().func;
        block_on(async {
            let mut cx = MethodCtx::new(Arc::clone(&is_zero_chain), 0);
            let ret = func(&recs, &[v!(0.001)], &Object::new(), &mut cx).await.unwrap();
            assert!(ret.into_value().unwrap().is_truthy());
            let mut cx = MethodCtx::new(Arc::clone(&is_zero_chain), 0);
            let ret = func(&recs, &[v!(0.01)], &Object::new(), &mut cx).await.unwrap();
            assert!(!ret.into_value().unwrap().is_truthy());
        });
    }

    /// `_get_conversion_rate` returns 1 for identical currencies
    /// (res_currency.py:348-350).
    #[test]
    fn test_conversion_rate_same_currency() {
        let (_chain, recs) = currency_recordset(0.01);
        let rate = block_on(async { get_conversion_rate(&recs, &recs, &recs, None, None).await.unwrap() });
        assert_eq!(rate.as_i64(), Some(1));
    }

    /// `_convert` returns 0.0 for a zero amount (res_currency.py:371-375).
    #[test]
    fn test_convert_zero_amount() {
        let (_chain, recs) = currency_recordset(0.01);
        let convert_chain =
            Arc::new(MethodChain::from_methods(vec![Method::new("_convert", _convert)]));
        let ret = block_on(async {
            let mut cx = MethodCtx::new(Arc::clone(&convert_chain), 0);
            let func = convert_chain.get(0).unwrap().func;
            func(&recs, &[v!(0.0)], &vals! {"round": false}, &mut cx)
                .await
                .unwrap()
        });
        assert_eq!(ret.into_value().unwrap().as_f64(), Some(0.0));
    }

    /// The `CachedSpec`s of the two `CachedModel`s are registered by `defs()`
    /// (res_currency.py:58-62).
    #[test]
    fn test_cached_specs() {
        let _ = defs();
        let spec = models_cached::cached_spec("res.currency").expect("res.currency spec");
        assert_eq!(spec.cached_data_fields[0], "name");
        assert!(spec.cached_data_fields.contains(&"rounding".to_string()));
        let spec = models_cached::cached_spec("res.lang").expect("res.lang spec");
        assert_eq!(spec.cached_data_fields[1], "code");
    }

    /// `rates_to_value` / `rates_of_value` roundtrip the rates mapping.
    #[test]
    fn test_rates_value_roundtrip() {
        let rates = vec![
            (1, (1.0, None)),
            (2, (0.95, Some(NaiveDate::from_ymd_opt(2026, 1, 31).unwrap()))),
        ];
        let value = rates_to_value(&rates);
        assert_eq!(rates_of_value(&value).unwrap(), rates);
    }
}
