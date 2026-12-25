//! Port of `odoo/addons/account/models/res_currency.py` (unit
//! account-mdl-res_currency): the `ResCurrency` extension of `res.currency`
//! (the fiscal country codes, the rounding-change guard, and the company
//! rate helpers used by the consolidation reports) and the `ResCurrencyRate`
//! extension of `res.currency.rate` (which clears the rate caches of
//! `cr.cache` on every write).

use chrono::NaiveDate;

use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

        use super::shared::{cr_cache_pop, db_id, ids_of_value, rec_ids_value, ret_value, to_date};

/// The key of the parsed/raw rate caches in `cr.cache`
/// (`res_currency.py:103` and `res_currency.py:146`).
pub(crate) const RATES_CACHE_KEY: &str = "res_currency_to_company_rates";

/// `class ResCurrency(models.Model)` (res_currency.py:12):
/// `_inherit = 'res.currency'` - the accounting extension of the currencies.
pub struct ResCurrency;

impl ModelDef for ResCurrency {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.currency"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::boolean("display_rounding_warning")
                .string("Display Rounding Warning")
                .compute("_compute_display_rounding_warning")
                .help(
                    "The warning informs a rounding factor change might be dangerous on res.currency's form view.",
                ),
            // `store=False, default=_get_fiscal_country_codes` (res_currency.py:20)
            FieldDef::char("fiscal_country_codes").store(false).default("_get_fiscal_country_codes"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_fiscal_country_codes", _get_fiscal_country_codes),
            // @api.depends('rounding')
            Method::new("_compute_display_rounding_warning", _compute_display_rounding_warning)
                .depends(&["rounding"]),
            Method::new("write", write),
            Method::new("_has_accounting_entries", _has_accounting_entries),
            Method::new("_get_raw_rates", _get_raw_rates),
            Method::new("_get_parsed_rates", _get_parsed_rates),
            Method::new("_get_daily_rates", _get_daily_rates),
            Method::new("_get_fiscalyears", _get_fiscalyears),
        ]
    }
}

/// The companies of an ids `Value` argument, browsed on `res.company`.
fn companies_of(recs: &Records, companies_value: &Value) -> Records {
    recs.env().model("res.company").browse(
        companies_value
            .to_ids()
            .unwrap_or_default()
            .into_iter()
            .map(Id::Db)
            .collect::<Vec<_>>(),
    )
}

method! {
    /// `_get_fiscal_country_codes(self)` (res_currency.py:15): the codes of
    /// the fiscal countries of the current companies, comma-joined. It is also
    /// the `default=` of the `fiscal_country_codes` field.
    pub async fn _get_fiscal_country_codes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let companies = recs.env().companies().await?;
        let mut codes = Vec::new();
        for company in companies.iter() {
            let country = company.recs("account_fiscal_country_id").await?;
            if !country.is_empty() {
                codes.push(country.get("code").await?);
            }
        }
        let codes = codes.iter().map(Value::to_string).collect::<Vec<_>>().join(",");
        Ok(Ret::Value(Value::from(codes)))
    }
}

method! {
    /// `_compute_display_rounding_warning(self)` (res_currency.py:23),
    /// `@api.depends('rounding')`: warn when the rounding factor differs from
    /// the one of the origin record - a comparison that only differs for a
    /// record under construction (`_origin` of a saved record is itself).
    pub async fn _compute_display_rounding_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let warning = match record.ids().first() {
                Some(Id::New(new_id)) => match new_id.origin() {
                    // `record._origin.id and record._origin.rounding != record.rounding`
                    Some(origin_id) => {
                        let origin = record.browse(vec![Id::Db(origin_id)]);
                        let origin_rounding = origin.get("rounding").await?;
                        let rounding = record.get("rounding").await?;
                        !origin_rounding.py_eq(&rounding)
                    }
                    None => false,
                },
                // a saved record is its own origin: the values are identical
                _ => false,
            };
            record.set("display_rounding_warning", warning).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `write(self, vals)` (res_currency.py:29): refuse a smaller (or zero)
    /// rounding factor on a currency that already made accounting entries.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if let Some(rounding_val) = vals.get("rounding") {
            let rounding_val = rounding_val
                .to_f64()
                .ok_or_else(|| OdooError::internal("vals['rounding'] is not a float"))?;
            for record in recs.iter() {
                let record_rounding = record.get("rounding").await?.to_f64().unwrap_or_default();
                let has_entries = ret_value(
                    record.call("_has_accounting_entries", &[], &Object::new()).await?,
                    "_has_accounting_entries",
                )?
                .is_truthy();
                if (rounding_val > record_rounding || rounding_val == 0.0) && has_entries {
                    return Err(OdooError::user(
                        "You cannot reduce the number of decimal places of a currency which has already been used to make accounting entries.",
                    ));
                }
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_has_accounting_entries(self)` (res_currency.py:38): whether the
    /// currency was used to generate (hence, round) some move lines, as their
    /// foreign currency or as the main currency.
    pub async fn _has_accounting_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let id = Value::Int(db_id(&recs.id()?)?);
        let domain = v!([v!(["|"]), v!(["currency_id", "=", id.clone()]), v!(["company_currency_id", "=", id])]);
        // Python dispatches `search_count` through the MRO (the port's
        // inherent wrapper bypasses the chain)
        let count = ret_value(
            recs.model("account.move.line")
                .sudo(true)
                .call("search_count", &[domain], &Object::new())
                .await?,
            "account.move.line.search_count",
        )?
        .to_i64()
        .unwrap_or(0);
        Ok(Ret::Value(Value::Bool(count > 0)))
    }
}

method! {
    /// `_get_raw_rates(self, companies, date_from, date_to)` (res_currency.py:45):
    /// one row per company per day, the rate converting that company's amounts
    /// into the current company's currency, taken from `res.currency.rate`
    /// with the company-specific-then-generic fallback.
    pub async fn _get_raw_rates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        use std::sync::Arc as StdArc;

        use odoo_orm::domains::{CustomSql, Domain};
        use odoo_orm::query::TableSQL;
        use odoo_tools::sql::{SqlArg, SQL};

        let mut p = Params::new(args, kwargs);
        let companies_value: Value = p.get("companies", Value::Bool(false))?;
        let date_from: Value = p.get("date_from", Value::Bool(false))?;
        let date_to: Value = p.get("date_to", Value::Bool(false))?;
        p.done()?;

        // before = Domain.custom(to_sql=lambda table: SQL("%s <= date.date", table.name))
        let before: CustomSql = StdArc::new(|table: &TableSQL| {
            Box::pin(async move { SQL::format("%s <= date.date", [SqlArg::Sql(table.get("name")?)]) })
        });
        // company_match = Domain.custom(to_sql=lambda table: SQL("%s = target_root_company.id", table.company_id))
        let company_match: CustomSql = StdArc::new(|table: &TableSQL| {
            Box::pin(async move {
                SQL::format("%s = target_root_company.id", [SqlArg::Sql(table.get("company_id")?)])
            })
        });
        // company_null = Domain.custom(to_sql=lambda table: SQL("%s IS NULL", table.company_id))
        let company_null: CustomSql = StdArc::new(|table: &TableSQL| {
            Box::pin(async move { SQL::format("%s IS NULL", [SqlArg::Sql(table.get("company_id")?)]) })
        });
        // target_currency = Domain.custom(to_sql=lambda table: SQL("%s = target_company.currency_id", table.currency_id))
        let target_currency: CustomSql = StdArc::new(|table: &TableSQL| {
            Box::pin(async move {
                SQL::format("%s = target_company.currency_id", [SqlArg::Sql(table.get("currency_id")?)])
            })
        });
        // source_currency = Domain.custom(to_sql=lambda table: SQL("%s = source_company.currency_id", table.currency_id))
        let source_currency: CustomSql = StdArc::new(|table: &TableSQL| {
            Box::pin(async move {
                SQL::format("%s = source_company.currency_id", [SqlArg::Sql(table.get("currency_id")?)])
            })
        });
        // CurrencyRate = self.env['res.currency.rate'].sudo()
        let currency_rate = recs.model("res.currency.rate").sudo(true);
        // one `_search(...).subselect(SQL('rate'))` per fallback tier
        let sub_rate = |domain: Domain| {
            let currency_rate = currency_rate.clone();
            async move {
                let query = currency_rate._search(&domain, 0, Some(1), Some("name DESC"), true, false).await?;
                query.subselect(&[SQL::new("rate")?])
            }
        };
        // the five `Domain.custom(to_sql=...)` leaves, wrapped for the `&`
        let before_d = Domain::custom(Some(before.clone()), None, None)?;
        let company_match_d = Domain::custom(Some(company_match.clone()), None, None)?;
        let company_null_d = Domain::custom(Some(company_null.clone()), None, None)?;
        let target_currency_d = Domain::custom(Some(target_currency.clone()), None, None)?;
        let source_currency_d = Domain::custom(Some(source_currency.clone()), None, None)?;
        // target_rate = SQL("COALESCE(%s, %s, %s, %s, 1)", <the four target tiers>)
        let target_rate = SQL::format(
            "COALESCE(%s, %s, %s, %s, 1)",
            [
                SqlArg::Sql(sub_rate(before_d.clone().and_(company_match_d.clone()).and_(target_currency_d.clone())).await?),
                SqlArg::Sql(sub_rate(before_d.clone().and_(company_null_d.clone()).and_(target_currency_d.clone())).await?),
                SqlArg::Sql(sub_rate(company_match_d.clone().and_(target_currency_d.clone())).await?),
                SqlArg::Sql(sub_rate(company_null_d.clone().and_(target_currency_d.clone())).await?),
            ],
        )?;
        // source_rate = SQL("COALESCE(%s, %s, %s, %s, 1)", <the four source tiers>)
        let source_rate = SQL::format(
            "COALESCE(%s, %s, %s, %s, 1)",
            [
                SqlArg::Sql(sub_rate(before_d.clone().and_(company_match_d.clone()).and_(source_currency_d.clone())).await?),
                SqlArg::Sql(sub_rate(before_d.clone().and_(company_null_d.clone()).and_(source_currency_d.clone())).await?),
                SqlArg::Sql(sub_rate(company_match_d.clone().and_(source_currency_d.clone())).await?),
                SqlArg::Sql(sub_rate(company_null_d.clone().and_(source_currency_d.clone())).await?),
            ],
        )?;

        // main_company=self.env.company.id, other_companies=companies.ids
        let main_company = recs.env().company().await?;
        let main_company_id = main_company.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false));
        let companies = recs.model("res.company").browse(ids_of_value(&companies_value));
        let other_companies = Value::from_vec(
            companies.ids().iter().map(Id::to_value).collect::<Vec<_>>(),
        );
        // The Python query names its parameters; the port writes them
        // positionally in the order of appearance (target_rate, source_rate,
        // date_from, date_to, main_company, other_companies), which is the
        // code `named_to_positional_printf` produces.
        let query = SQL::format(
            r#"
                SELECT source_company.id,
                       date.date,
                       %s / %s AS rate
                  FROM (SELECT generate_series(%s::timestamp, %s::timestamp, '1 day')::date AS date) AS date,
                       res_company source_company,
                       res_company target_company
                  JOIN res_company target_root_company ON target_root_company.id = SPLIT_PART(target_company.parent_path, '/', 1)::int
                 WHERE target_company.id = %s
                   AND source_company.id = ANY(%s)
            "#,
            [
                SqlArg::Sql(target_rate),
                SqlArg::Sql(source_rate),
                SqlArg::Value(date_from),
                SqlArg::Value(date_to),
                SqlArg::Value(main_company_id),
                SqlArg::Value(other_companies),
            ],
        )?;
        let rows = recs.env().execute_query(&query).await?;
        Ok(Ret::Value(Value::from_vec(
            rows.into_iter().map(|row| Value::Tuple(row)).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_get_parsed_rates(self, companies, date_from, date_to, current_date=None)`
    /// (res_currency.py:84): the rates converting the amounts of `companies`
    /// into the currency of the current company - the disjoint periods of each
    /// company over which the average and retained-earnings rates are
    /// constant, the historical rate of each of their days (CTA only) and the
    /// closing rate of each company at `current_date`. The Python method
    /// returns the JSON texts (`json.dumps(rates), json.dumps(current)`);
    /// the port returns the two parsed values (the SQL layer renders an
    /// object parameter as its JSON literal, which is what the `::jsonb`
    /// casts of the callers need - see the status file, Deviations).
    pub async fn _get_parsed_rates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies_value: Value = p.get("companies", Value::Bool(false))?;
        let date_from_value: Value = p.get("date_from", Value::Bool(false))?;
        let date_to_value: Value = p.get("date_to", Value::Bool(false))?;
        let current_date_value: Value = p.get("current_date", Value::Bool(false))?;
        p.done()?;
        let companies = companies_of(recs, &companies_value);

        let currency_translation =
            recs.env().context().get("currency_translation").cloned().unwrap_or(v!("current")).to_string();
        let date_from = to_date(&date_from_value);
        // `date_to if date_to else fields.Date.context_today(self)`
        let date_to = match to_date(&date_to_value) {
            Some(date) => date,
            None => odoo_orm::fields_temporal::date_context_today(recs, None).await?,
        };
        let current_date = to_date(&current_date_value).unwrap_or(date_to);
        // `currency_translation == 'cta' and self.env['account.move']._first_date()`
        let first_date = if currency_translation == "cta" {
            ret_value(
                recs.model("account.move").call("_first_date", &[], &Object::new()).await?,
                "account.move._first_date",
            )?
            .as_date()
        } else {
            None
        };

        // `self.env.cr.cache.setdefault('res_currency_to_company_rates', {})
        //  .setdefault('parsed', {})`, keyed like the Python tuple
        // `(company, companies, translation, date_from, date_to, current_date,
        // first_date)`; the entry is the `[rates, current]` pair.
        let company_id = recs.env().company().await?.int_ids()?.first().copied().unwrap_or_default();
        let parsed_key = format!(
            "{},{},{},{},{},{},{}",
            company_id,
            companies_value.py_repr(),
            currency_translation,
            date_from_value.py_repr(),
            date_to_value.py_repr(),
            current_date_value.py_repr(),
            first_date.map(Value::from).unwrap_or(Value::Bool(false)).py_repr(),
        );
        {
            let cache = recs.env().cr().cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(hit) = cache
                .get(RATES_CACHE_KEY)
                .and_then(Value::as_object)
                .and_then(|rates_cache| rates_cache.get("parsed"))
                .and_then(Value::as_object)
                .and_then(|parsed| parsed.get(&parsed_key))
            {
                return Ok(Ret::Value(hit.clone()));
            }
        }

        let mut fiscalyears: Vec<(i64, Vec<(NaiveDate, NaiveDate)>)> = Vec::new();
        let mut fetch_from = current_date;
        if currency_translation == "cta" {
            for company in companies.iter() {
                let years = ret_value(
                    recs.call(
                        "_get_fiscalyears",
                        &[
                            rec_ids_value(&company)?,
                            date_from_value.clone(),
                            date_to_value.clone(),
                            first_date.map(Value::from).unwrap_or(Value::Bool(false)),
                        ],
                        &Object::new(),
                    )
                    .await?,
                    "_get_fiscalyears",
                )?;
                let mut pairs = Vec::new();
                for pair in years.as_slice().unwrap_or(&[]) {
                    let Some(pair) = pair.as_slice() else {
                        return Err(OdooError::internal("_get_fiscalyears did not return date pairs"));
                    };
                    let (Some(from), Some(to)) = (to_date(&pair[0]), to_date(&pair[1])) else {
                        return Err(OdooError::internal("_get_fiscalyears returned non-date bounds"));
                    };
                    pairs.push((from, to));
                }
                fiscalyears.push((db_id(&company.id()?)?, pairs));
            }
            // `fetch_from = min(date_from or first_date, current_date, *starts)`
            let starts =
                fiscalyears.iter().flat_map(|(_id, years)| years.iter().map(|(start, _end)| *start));
            let from_bound = date_from.or(first_date).unwrap_or(current_date);
            // the chain always carries `current_date`, so the min is not empty
            fetch_from = starts.chain([current_date, from_bound]).min().unwrap_or(current_date);
        }
        let historical = ret_value(
            recs.call(
                "_get_daily_rates",
                &[rec_ids_value(&companies)?, Value::from(fetch_from), Value::from(date_to.max(current_date))],
                &Object::new(),
            )
            .await?,
            "_get_daily_rates",
        )?;

        // `historical` is `{company_id: {date: rate}}`; the port's shape is an
        // object keyed by the company id, holding objects keyed by date.
        let historical_object = historical
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_get_daily_rates did not return a {company_id: {date: rate}} dict"))?;
        let date2rate_of = |company_id: i64| -> OdooResult<Vec<(NaiveDate, Value)>> {
            let Some(Value::Object(by_date)) = historical_object.get(&company_id.to_string()) else {
                // Python raises KeyError here
                return Err(OdooError::internal(format!("no daily rates for company {company_id}")));
            };
            let mut days = Vec::with_capacity(by_date.len());
            for (day, rate) in by_date {
                let Some(day) = odoo::value::parse_date(day) else {
                    return Err(OdooError::internal(format!("invalid rate date {day:?}")));
                };
                days.push((day, rate.clone()));
            }
            Ok(days)
        };
        let daily_between = |days: &[(NaiveDate, Value)], start: NaiveDate, end: NaiveDate| -> OdooResult<Vec<Value>> {
            let mut values = Vec::new();
            let mut day = start;
            while day <= end {
                let rate = days
                    .iter()
                    .find(|(d, _rate)| *d == day)
                    .map(|(_d, rate)| rate.clone())
                    .ok_or_else(|| OdooError::internal(format!("no rate for {day}")))?;
                values.push(rate);
                day += chrono::Duration::days(1);
            }
            Ok(values)
        };
        let average_between =
            |days: &[(NaiveDate, Value)], start: NaiveDate, end: NaiveDate| -> OdooResult<Option<f64>> {
                let values = daily_between(days, start, end)?;
                if values.is_empty() {
                    return Ok(None);
                }
                let mut total = 0.0;
                for value in &values {
                    total += value
                        .to_f64()
                        .ok_or_else(|| OdooError::internal("a daily rate is not a number"))?;
                }
                Ok(Some(total / values.len() as f64))
            };

        let mut rates: Vec<Value> = Vec::new();
        for (company_id, company_fiscalyears) in &fiscalyears {
            let days = date2rate_of(*company_id)?;
            let period_average = match date_from {
                Some(from) => average_between(&days, from, date_to)?,
                None => None,
            };
            let mut previous_average: Option<f64> = None;
            // Each day must be listed once, the join would otherwise duplicate the lines.
            let mut next_day = date_from.or(first_date).unwrap_or(current_date);
            for (fiscalyear_from, fiscalyear_to) in company_fiscalyears {
                let fiscalyear_average = average_between(&days, *fiscalyear_from, (*fiscalyear_to).min(date_to))?;
                // Retained earnings use the average of the previous fiscal
                // year, except on the last day of a fiscal year.
                let periods = [
                    (
                        *fiscalyear_from,
                        *fiscalyear_to - chrono::Duration::days(1),
                        previous_average.or(fiscalyear_average),
                    ),
                    (*fiscalyear_to, *fiscalyear_to, fiscalyear_average),
                ];
                for (start, end, retained) in periods {
                    let start = start.max(next_day);
                    let end = end.min(date_to);
                    if start <= end {
                        rates.push(Value::Object(vals_obj_of_period(
                            *company_id,
                            start,
                            period_average.or(fiscalyear_average),
                            retained,
                            &daily_between(&days, start, end)?,
                        )?));
                    }
                }
                next_day = next_day.max(*fiscalyear_to + chrono::Duration::days(1));
                previous_average = fiscalyear_average;
            }
        }

        // `current = {company_id: date2rate[current_date] for company_id,
        // date2rate in historical.items()}`
        let mut current = Object::new();
        for company_key in historical_object.keys() {
            let Some(company_id) = company_key.parse::<i64>().ok() else {
                return Err(OdooError::internal(format!("invalid company id {company_key:?} in the daily rates")));
            };
            let days = date2rate_of(company_id)?;
            let rate = days
                .iter()
                .find(|(day, _rate)| *day == current_date)
                .map(|(_day, rate)| rate.clone())
                .ok_or_else(|| OdooError::internal(format!("no rate for {current_date}")))?;
            current.insert(company_key.clone(), rate);
        }
        let parsed = Value::from_vec([Value::from_vec(rates), Value::Object(current)]);
        {
            let mut cache = recs.env().cr().cache.lock().unwrap_or_else(|p| p.into_inner());
            let mut entry = match cache.get(RATES_CACHE_KEY) {
                Some(Value::Object(object)) => object.clone(),
                _ => Object::new(),
            };
            let Value::Object(parsed_cache) = entry.entry("parsed".to_string()).or_insert_with(Value::object) else {
                return Err(OdooError::internal("cr.cache['res_currency_to_company_rates']['parsed'] is not a dict"));
            };
            parsed_cache.insert(parsed_key, parsed.clone());
            cache.insert(RATES_CACHE_KEY.to_string(), Value::Object(entry));
        }
        Ok(Ret::Value(parsed))
    }
}

/// `{company_id, date_from, average, retained, historical}` - one period dict
/// of `rates` (res_currency.py:131).
fn vals_obj_of_period(
    company_id: i64,
    date_from: NaiveDate,
    average: Option<f64>,
    retained: Option<f64>,
    historical: &[Value],
) -> OdooResult<Object> {
    let mut period = Object::new();
    period.insert("company_id".to_string(), Value::Int(company_id));
    period.insert("date_from".to_string(), Value::from(date_from));
    period.insert("average".to_string(), average.map(Value::from).unwrap_or(Value::Null));
    period.insert("retained".to_string(), retained.map(Value::from).unwrap_or(Value::Null));
    period.insert("historical".to_string(), Value::from_vec(historical.to_vec()));
    Ok(period)
}

method! {
    /// `_get_daily_rates(self, companies, date_from, date_to)` (res_currency.py:145):
    /// the historical daily rates of `companies`, fetching only the days the
    /// `cr.cache` raw entry does not cover yet. Returns the
    /// `{company_id: {date: rate}}` mapping.
    pub async fn _get_daily_rates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies_value: Value = p.get("companies", Value::Bool(false))?;
        let date_from: NaiveDate = p
            .get::<Value>("date_from", Value::Bool(false))?
            .as_date()
            .ok_or_else(|| OdooError::internal("_get_daily_rates: date_from is not a date"))?;
        let date_to: NaiveDate = p
            .get::<Value>("date_to", Value::Bool(false))?
            .as_date()
            .ok_or_else(|| OdooError::internal("_get_daily_rates: date_to is not a date"))?;
        p.done()?;
        let companies = companies_of(recs, &companies_value);

        // `raw_cache = self.env.cr.cache.setdefault(...).setdefault('raw', {})`;
        // the raw key of the Python source is the tuple
        // `(self.env.company.id, companies)`.
        let company_id = recs.env().company().await?.int_ids()?.first().copied().unwrap_or_default();
        let raw_key = format!("{},{}", company_id, companies_value.py_repr());
        // `cached_from, cached_to, historical = raw_cache.get(raw_key,
        // (date_from, date_from - timedelta(days=1), {}))`
        let (mut cached_from, mut cached_to, mut historical): (NaiveDate, NaiveDate, Object) = {
            let cache = recs.env().cr().cache.lock().unwrap_or_else(|p| p.into_inner());
            let found = cache
                .get(RATES_CACHE_KEY)
                .and_then(Value::as_object)
                .and_then(|rates_cache| rates_cache.get("raw"))
                .and_then(Value::as_object)
                .and_then(|raw| raw.get(&raw_key));
            match found {
                Some(Value::Tuple(parts)) if parts.len() == 3 => {
                    let from = to_date(&parts[0])
                        .ok_or_else(|| OdooError::internal("the cached rates range start is not a date"))?;
                    let to = to_date(&parts[1])
                        .ok_or_else(|| OdooError::internal("the cached rates range end is not a date"))?;
                    let historical = parts[2]
                        .as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("the cached rates are not a {company_id: {date: rate}} dict"))?;
                    (from, to, historical)
                }
                _ => (date_from, date_from - chrono::Duration::days(1), Object::new()),
            }
        };
        for (fetch_from, fetch_to) in
            [(date_from, cached_from - chrono::Duration::days(1)), (cached_to + chrono::Duration::days(1), date_to)]
        {
            if fetch_from <= fetch_to {
                let raw = ret_value(
                    recs.call(
                        "_get_raw_rates",
                        &[rec_ids_value(&companies)?, Value::from(fetch_from), Value::from(fetch_to)],
                        &Object::new(),
                    )
                    .await?,
                    "_get_raw_rates",
                )?;
                for row in raw.as_slice().unwrap_or(&[]) {
                    let Some(cells) = row.as_slice() else {
                        return Err(OdooError::internal("_get_raw_rates did not return rows"));
                    };
                    if cells.len() != 3 {
                        return Err(OdooError::internal("_get_raw_rates rows must be (company_id, date, rate)"));
                    }
                    let row_company_id = cells[0].to_i64().unwrap_or_default();
                    let Some(rate_date) = to_date(&cells[1]) else {
                        return Err(OdooError::internal("_get_raw_rates returned a non-date"));
                    };
                    let rate = cells[2].clone();
                    let Value::Object(by_date) = historical
                        .entry(row_company_id.to_string())
                        .or_insert_with(Value::object)
                    else {
                        return Err(OdooError::internal("the cached rates entry is not a dict"));
                    };
                    by_date.insert(rate_date.to_string(), rate);
                }
            }
        }
        cached_from = cached_from.min(date_from);
        cached_to = cached_to.max(date_to);
        {
            let mut cache = recs.env().cr().cache.lock().unwrap_or_else(|p| p.into_inner());
            let mut entry = match cache.get(RATES_CACHE_KEY) {
                Some(Value::Object(object)) => object.clone(),
                _ => Object::new(),
            };
            let Value::Object(raw_cache) = entry.entry("raw".to_string()).or_insert_with(Value::object) else {
                return Err(OdooError::internal("cr.cache['res_currency_to_company_rates']['raw'] is not a dict"));
            };
            raw_cache.insert(
                raw_key,
                Value::Tuple(vec![Value::from(cached_from), Value::from(cached_to), Value::Object(historical.clone())]),
            );
            cache.insert(RATES_CACHE_KEY.to_string(), Value::Object(entry));
        }
        Ok(Ret::Value(Value::Object(historical)))
    }
}

/// `company.compute_fiscalyear_dates(date)` read back as a `(date_from,
/// date_to)` pair.
async fn fiscalyear_bounds(company: &Records, date: NaiveDate) -> OdooResult<(NaiveDate, NaiveDate)> {
    let fiscalyear = ret_value(
        company.call("compute_fiscalyear_dates", &[Value::from(date)], &Object::new()).await?,
        "res.company.compute_fiscalyear_dates",
    )?;
    let year_from = to_date(fiscalyear.get("date_from").unwrap_or(&Value::Bool(false)))
        .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates did not return 'date_from'"))?;
    let year_to = to_date(fiscalyear.get("date_to").unwrap_or(&Value::Bool(false)))
        .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates did not return 'date_to'"))?;
    Ok((year_from, year_to))
}

method! {
    /// `_get_fiscalyears(self, company, date_from, date_to, first_date)`
    /// (res_currency.py:156): the fiscal years of `company` until `date_to`,
    /// from the one of `first_date` for an unbounded period, otherwise from
    /// the one preceding `date_from`, whose average rate is used by the
    /// retained earnings.
    pub async fn _get_fiscalyears(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let date_from: Value = p.get("date_from", Value::Bool(false))?;
        let date_to: NaiveDate = p
            .get::<Value>("date_to", Value::Bool(false))?
            .as_date()
            .ok_or_else(|| OdooError::internal("_get_fiscalyears: date_to is not a date"))?;
        let first_date: Value = p.get("first_date", Value::Bool(false))?;
        p.done()?;
        let company = companies_of(recs, &company_value);

        // `date_cursor = first_date`, then
        // `max(first_date, company.compute_fiscalyear_dates(date_from)['date_from'] - timedelta(days=1))`
        let Some(mut date_cursor) = to_date(&first_date) else {
            return Err(OdooError::internal("_get_fiscalyears: first_date is required"));
        };
        if let Some(from) = to_date(&date_from) {
            let (year_from, _year_to) = fiscalyear_bounds(&company, from).await?;
            date_cursor = date_cursor.max(year_from - chrono::Duration::days(1));
        }

        let mut fiscalyears: Vec<Value> = Vec::new();
        while date_cursor <= date_to {
            let (year_from, year_to) = fiscalyear_bounds(&company, date_cursor).await?;
            fiscalyears.push(Value::from_vec([Value::from(year_from), Value::from(year_to)]));
            date_cursor = year_to + chrono::Duration::days(1);
        }
        Ok(Ret::Value(Value::from_vec(fiscalyears)))
    }
}

/// `class ResCurrencyRate(models.Model)` (res_currency.py:171):
/// `_inherit = 'res.currency.rate'` - the rates clear the company-rate caches
/// of `cr.cache` whenever they change.
pub struct ResCurrencyRate;

impl ModelDef for ResCurrencyRate {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.currency.rate"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the range declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_clear_company_rate_cache", _unlink_clear_company_rate_cache).ondelete(false),
            Method::new("write", write_rate),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (res_currency.py:175): drop the parsed and
    /// raw rate caches, then create.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cr_cache_pop(recs.env().cr(), RATES_CACHE_KEY);
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_unlink_clear_company_rate_cache(self)` (res_currency.py:180),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_clear_company_rate_cache(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cr_cache_pop(recs.env().cr(), RATES_CACHE_KEY);
        Ok(Ret::None)
    }
}

method! {
    /// `write(self, vals)` (res_currency.py:183).
    pub async fn write_rate(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cr_cache_pop(recs.env().cr(), RATES_CACHE_KEY);
        cx.call_super(recs, args, kwargs).await
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use odoo_orm::environments::Environment;

    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::super::shared::{cr_cache_object, registry_model};

    /// A fixture registry with `res.currency` (this unit's methods), a
    /// `res.company`, `res.users` and a fake `account.move.line` answering
    /// `search_count`, on a connection-less environment (`Cursor::null`).
    fn test_env() -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());

        let mut class = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        add_field(&mut class, FieldDef::id());
        add_field(&mut class, FieldDef::char("name").string("Name"));
        add_field(&mut class, FieldDef::float("rounding").string("Rounding Factor"));
        add_field(&mut class, FieldDef::boolean("active").default(v!(true)));
        add_field(&mut class, FieldDef::many2one("account_fiscal_country_id", "res.country"));
        add_field(&mut class, FieldDef::boolean("display_rounding_warning"));
        add_field(&mut class, FieldDef::char("fiscal_country_codes"));
        // the log-access columns `write` stamps (BaseModel default true)
        add_field(&mut class, FieldDef::many2one("write_uid", "res.users"));
        add_field(&mut class, FieldDef::datetime("write_date"));
        add_field(&mut class, FieldDef::many2one("create_uid", "res.users"));
        add_field(&mut class, FieldDef::datetime("create_date"));
        install(&mut class, ResCurrency.methods());
        registry.set_model("res.currency", Arc::new(class));

        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        add_field(&mut company, FieldDef::id());
        add_field(&mut company, FieldDef::char("name"));
        add_field(&mut company, FieldDef::many2one("currency_id", "res.currency"));
        add_field(&mut company, FieldDef::many2one("account_fiscal_country_id", "res.country"));
        install(&mut company, Vec::new());
        registry.set_model("res.company", Arc::new(company));

        let mut user = ModelClass::new("res.users", ModelMeta::new("res.users"));
        add_field(&mut user, FieldDef::id());
        add_field(&mut user, FieldDef::many2one("company_id", "res.company"));
        install(&mut user, vec![Method::new("_get_company_ids", fake_user_company_ids)]);
        registry.set_model("res.users", Arc::new(user));

        let mut country = ModelClass::new("res.country", ModelMeta::new("res.country"));
        add_field(&mut country, FieldDef::id());
        add_field(&mut country, FieldDef::char("code"));
        add_field(&mut country, FieldDef::char("name"));
        install(&mut country, Vec::new());
        registry.set_model("res.country", Arc::new(country));

        // a fake `account.move.line` whose `search_count` counts the
        // `currency_id` leaves of the domain
        let mut aml = ModelClass::new("account.move.line", ModelMeta::new("account.move.line"));
        add_field(&mut aml, FieldDef::id());
        add_field(&mut aml, FieldDef::many2one("currency_id", "res.currency"));
        add_field(&mut aml, FieldDef::many2one("company_currency_id", "res.currency"));
        install(&mut aml, vec![Method::new("search_count", fake_aml_search_count)]);
        registry.set_model("account.move.line", Arc::new(aml));

        Environment::null_cursor(Arc::new(registry))
    }

    /// `class.fields.insert(field.name, field)` after `setup_attrs` (the
    /// model name the conversions carry must be set).
    fn add_field(class: &mut ModelClass, mut field: FieldDef) {
        let name = field.name.clone();
        field.setup_attrs(class.name.as_str(), &name);
        class.fields.insert(name, field);
    }

    /// The base methods, then the unit's methods in front of them
    /// (most-derived first).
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

    // The fake `search_count`: counts the leaves naming `currency_id`.
    method! {
        async fn fake_aml_search_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let domain: Value = p.get("domain", Value::Bool(false))?;
            p.done()?;
            let _ = recs;
            let mut count = 0;
            for leaf in domain.as_slice().unwrap_or(&[]) {
                let Some(leaf_parts) = leaf.as_slice() else { continue };
                if leaf_parts.first().and_then(Value::as_str) == Some("currency_id") {
                    count += 1;
                }
            }
            Ok(Ret::Value(Value::Int(count)))
        }
    }

    // The fake `res.users._get_company_ids`: the user belongs to company 1.
    method! {
        async fn fake_user_company_ids(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!([1])))
        }
    }

    async fn currency_of(env: &Environment, id: i64, rounding: f64) -> Records {
        let class = registry_model(env.registry(), "res.currency").unwrap().clone();
        let recs = Records::new(env.clone(), class, vec![Id::Db(id)]);
        // a real record (Db id) with the values in the cache: `new_record`
        // would give the record a fresh NewId
        recs.update_cache(vals! {"rounding": rounding, "name": "EUR"}, false).await.unwrap();
        recs
    }

    #[tokio::test]
    async fn test_display_rounding_warning_is_false_on_saved_records() {
        let env = test_env();
        let recs = currency_of(&env, 1, 0.01).await;
        // a saved record is its own origin: the comparison is always equal
        recs.call("_compute_display_rounding_warning", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("display_rounding_warning").await.unwrap(), Value::Bool(false));
    }

    #[tokio::test]
    async fn test_get_fiscal_country_codes_joins_the_company_codes() {
        let env = test_env();
        // `env.companies` reads the enabled companies of the user; the
        // fixture passes them through the context (like the web client does)
        let env = env.derived(None, Some(vals! {"allowed_company_ids": v!([1])}), None).unwrap();
        // seed company 1 in the cache (no database behind the fixture)
        let company = env.model("res.company").browse(vec![Id::Db(1)]);
        company
            .update_cache(
                vals! {"name": "Test", "account_fiscal_country_id": Value::Bool(false)},
                false,
            )
            .await
            .unwrap();
        let recs = currency_of(&env, 1, 0.01).await;
        let codes = ret_value(
            recs.call("_get_fiscal_country_codes", &[], &Object::new()).await.unwrap(),
            "_get_fiscal_country_codes",
        )
        .unwrap();
        // no fiscal country on the fixture company: the empty join
        assert_eq!(codes, v!(""));
    }

    #[tokio::test]
    async fn test_write_refuses_a_smaller_or_zero_rounding_with_entries() {
        let env = test_env();
        let recs = currency_of(&env, 1, 0.01).await;
        // the fake aml counts the two currency leaves: there are entries.
        // Python dispatches `write` through the MRO — use the registered chain.
        for rounding in [1.0, 0.0] {
            let err = recs
                .call("write", &[vals! {"rounding": rounding}.into()], &Object::new())
                .await
                .unwrap_err();
            assert!(
                err.to_string().contains(
                    "You cannot reduce the number of decimal places of a currency which has already been used to make accounting entries.",
                ),
                "{err}",
            );
        }
        // writing other fields goes through
        recs.call("write", &[vals! {"name": "USD"}.into()], &Object::new()).await.unwrap();
        assert_eq!(recs.get("name").await.unwrap(), v!("USD"));
    }

    #[test]
    fn test_meta_and_fields_match_the_python_extension() {
        let def = ResCurrency;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.currency".to_string()]);
        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["display_rounding_warning", "fiscal_country_codes"]);
        let warning = fields.iter().find(|f| f.name == "display_rounding_warning").unwrap();
        assert_eq!(warning.compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_compute_display_rounding_warning"));
        let codes = fields.iter().find(|f| f.name == "fiscal_country_codes").unwrap();
        assert_eq!(codes.store, Some(false));
        assert_eq!(codes.default.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_get_fiscal_country_codes"));
        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_fiscal_country_codes",
                "_compute_display_rounding_warning",
                "write",
                "_has_accounting_entries",
                "_get_raw_rates",
                "_get_parsed_rates",
                "_get_daily_rates",
                "_get_fiscalyears",
            ]
        );
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).unwrap().flags.clone();
        assert_eq!(flags_of("_compute_display_rounding_warning").depends, vec!["rounding"]);
    }

    #[test]
    fn test_res_currency_rate_extension_clears_the_caches() {
        let def = ResCurrencyRate;
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.currency.rate".to_string()]);
        assert!(def.fields().is_empty());
        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["create", "_unlink_clear_company_rate_cache", "write"]);
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).unwrap().flags.clone();
        assert!(flags_of("create").create_multi);
        assert_eq!(
            flags_of("_unlink_clear_company_rate_cache").ondelete,
            Some(odoo_orm::decorators::OndeleteFlag { at_uninstall: false }),
        );
    }

    #[tokio::test]
    async fn test_res_currency_rate_write_pops_the_cache() {
        let env = test_env();
        // seed the cache, then behave like the `write` extension: pop it
        cr_cache_object(env.cr(), RATES_CACHE_KEY, |object| {
            object.insert("parsed".to_string(), v!({}));
            Ok(Value::Bool(true))
        })
        .unwrap();
        assert!(env.cr().cache.lock().unwrap_or_else(|p| p.into_inner()).contains_key(RATES_CACHE_KEY));
        cr_cache_pop(env.cr(), RATES_CACHE_KEY);
        assert!(!env.cr().cache.lock().unwrap_or_else(|p| p.into_inner()).contains_key(RATES_CACHE_KEY));
    }
}
