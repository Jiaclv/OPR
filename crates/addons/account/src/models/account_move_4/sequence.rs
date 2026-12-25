//! Port of `odoo/addons/account/models/account_move.py` lines 4355-4498 (unit
//! account-mdl-account_move_4): the sequence.mixin overrides of
//! `AccountMove` — the date-sequence constraint switch, the last-sequence
//! domain, the sequence date info/range and the starting sequence.

use chrono::{Datelike, NaiveDate};

use odoo::prelude::*;

use odoo_tools::date_utils::get_month;

use odoo_tools::sql::{SqlArg, SQL};

use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{MethodCtx, Params, Ret};
use odoo_orm::records::Records;

use super::{m2o_id_of, origin_id_of, ret_value};

/// `self._sequence_monthly_regex` (account_move.py:94) through the dispatch
/// (the registered override of this unit, falling back on the mixin).
async fn sequence_monthly_regex(recs: &Records) -> OdooResult<String> {
    let regex = ret_value(
        recs.call("_sequence_monthly_regex", &[], &Object::new()).await?,
        "account.move._sequence_monthly_regex",
    )?;
    Ok(regex.to_string())
}

/// `self._sequence_yearly_regex` (account_move.py:98) through the dispatch.
async fn sequence_yearly_regex(recs: &Records) -> OdooResult<String> {
    let regex = ret_value(
        recs.call("_sequence_yearly_regex", &[], &Object::new()).await?,
        "account.move._sequence_yearly_regex",
    )?;
    Ok(regex.to_string())
}

// ---------------------------------------------------------------------------
// The `_sequence_*_regex` properties (account_move.py:93-111) and the
// `_sequence_index` class attribute (account_move.py:89) — OVERRIDES
// sequence.mixin. The mixin's defaults (sequence_mixin.py:44-45) are
// registered by the `sequence.mixin` port (`crate::models::res_currency`);
// `cx.call_super` reaches them.
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_sequence_index` (account_move.py:89): OVERRIDES sequence.mixin —
    /// `journal_id`.
    pub(crate) async fn _sequence_index(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!("journal_id")))
    }
}

/// `journal_id.sequence_override_regex or super()._sequence_<name>_regex` —
/// the shared body of the five `@property _sequence_*_regex` overrides
/// (account_move.py:93-111).
async fn sequence_override_regex_or_super(
    recs: &Records,
    args: &[Value],
    kwargs: &Object,
    cx: &mut MethodCtx,
) -> OdooResult<Ret> {
    Params::new(args, kwargs).done()?;
    let override_regex = recs.recs("journal_id").await?.get("sequence_override_regex").await?;
    if override_regex.is_truthy() {
        Ok(Ret::Value(override_regex))
    } else {
        // Python: `or super()._sequence_<name>_regex()`
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_sequence_monthly_regex(self)` — `@property` (account_move.py:94),
    /// OVERRIDES sequence.mixin.
    pub(crate) async fn _sequence_monthly_regex(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        sequence_override_regex_or_super(recs, args, kwargs, cx).await
    }
}

odoo_orm::method! {
    /// `_sequence_yearly_regex(self)` — `@property` (account_move.py:98),
    /// OVERRIDES sequence.mixin.
    pub(crate) async fn _sequence_yearly_regex(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        sequence_override_regex_or_super(recs, args, kwargs, cx).await
    }
}

odoo_orm::method! {
    /// `_sequence_year_range_regex(self)` — `@property` (account_move.py:102),
    /// OVERRIDES sequence.mixin.
    pub(crate) async fn _sequence_year_range_regex(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        sequence_override_regex_or_super(recs, args, kwargs, cx).await
    }
}

odoo_orm::method! {
    /// `_sequence_fixed_regex(self)` — `@property` (account_move.py:106),
    /// OVERRIDES sequence.mixin.
    pub(crate) async fn _sequence_fixed_regex(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        sequence_override_regex_or_super(recs, args, kwargs, cx).await
    }
}

odoo_orm::method! {
    /// `_sequence_year_range_monthly_regex(self)` — `@property`
    /// (account_move.py:110), OVERRIDES sequence.mixin.
    pub(crate) async fn _sequence_year_range_monthly_regex(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        sequence_override_regex_or_super(recs, args, kwargs, cx).await
    }
}

/// The number of days of a month (`calendar.monthrange(year, month)[1]`).
fn month_days(year: i32, month: u32) -> NaiveDate {
    let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .expect("the first day of a month exists")
        .pred_opt()
        .expect("the month has at least one day")
}

odoo_orm::method! {
    /// `_must_check_constrains_date_sequence()` (account_move.py:4355):
    /// OVERRIDES sequence.mixin.
    pub(crate) async fn _must_check_constrains_date_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let state = recs.get("state").await?;
        let document_sequence_editable = recs.get("document_sequence_editable").await?.is_truthy();
        Ok(Ret::Value(Value::from(
            state.py_eq(&v!("posted")) && !document_sequence_editable,
        )))
    }
}

odoo_orm::method! {
    /// `_get_last_sequence_domain(relaxed=False)` (account_move.py:4359):
    /// EXTENDS account sequence.mixin — the SQL condition restricting the
    /// candidates for the next sequence number.
    ///
    /// Deviation: the Python method returns a `SQL` object, which cannot
    /// travel in a `Ret` (contract §13); the registered form returns the
    /// `[sql, params]` tuple (`SQL::sql_tuple()`), the wire convention the
    /// `sequence.mixin._get_last_sequence` reader (unit account-mdl-res_currency)
    /// parses back.
    pub(crate) async fn _get_last_sequence_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let relaxed: bool = p.get("relaxed", false)?;
        p.done()?;
        let sql = get_last_sequence_domain_impl(recs, relaxed).await?;
        let (code, params) = sql.sql_tuple();
        Ok(Ret::Value(v!([code, v!(params)])))
    }
}

/// `_get_last_sequence_domain(relaxed=False)` (account_move.py:4359): the
/// ported logic of the registered method — returns the SQL condition.
pub(crate) async fn get_last_sequence_domain_impl(recs: &Records, relaxed: bool) -> OdooResult<SQL> {
    recs.ensure_one()?;
    let journal = recs.recs("journal_id").await?;
    let move_date = recs.get("date").await?;
    if !move_date.is_truthy() || journal.is_empty() {
        return SQL::new("FALSE");
    }
    let mut condition = SQL::format(
        "journal_id = %s AND name != '/'",
        [SqlArg::Value(m2o_id_of(&journal))],
    )?;
    // Python: `is_payment = self.origin_payment_id or self.env.context.get('is_payment')`
    let origin_payment = recs.recs("origin_payment_id").await?;
    let is_payment = !origin_payment.is_empty()
        || recs.env().context().get("is_payment").map(Value::is_truthy).unwrap_or(false);

    if !relaxed {
        // Python: `domain = [('journal_id', '=', self.journal_id.id),
        //            ('id', '!=', self.id or self._origin.id),
        //            ('name', 'not in', ('/', '', False))]`
        let self_id = match recs.id()? {
            Id::Db(id) => Value::Int(id),
            Id::New(_) => origin_id_of(recs).map(Value::Int).unwrap_or(Value::Bool(false)),
        };
        let mut domain = vec![
            Value::Tuple(vec![v!("journal_id"), v!("="), m2o_id_of(&journal)]),
            Value::Tuple(vec![v!("id"), v!("!="), self_id]),
            Value::Tuple(vec![
                v!("name"),
                v!("not in"),
                Value::Tuple(vec![v!("/"), v!(""), Value::Bool(false)]),
            ]),
        ];
        // Python: `if self.journal_id.refund_sequence:`
        if journal.get("refund_sequence").await?.is_truthy() {
            let refund_types = Value::Tuple(vec![v!("out_refund"), v!("in_refund")]);
            let move_type = recs.get("move_type").await?;
            let operator = if move_type.py_eq(&v!("out_refund")) || move_type.py_eq(&v!("in_refund")) {
                "in"
            } else {
                "not in"
            };
            domain.push(Value::Tuple(vec![v!("move_type"), Value::from(operator), refund_types]));
        }
        // Python: `if self.journal_id.payment_sequence:`
        if journal.get("payment_sequence").await?.is_truthy() {
            let operator = if is_payment { "!=" } else { "=" };
            domain.push(Value::Tuple(vec![v!("origin_payment_id"), Value::from(operator), Value::Bool(false)]));
        }
        // Python: `if self.journal_id.is_self_billing:`
        if journal.get("is_self_billing").await?.is_truthy() {
            let partner = recs.recs("partner_id").await?;
            if !partner.is_empty() {
                let commercial_partner = partner.recs("commercial_partner_id").await?;
                domain.push(Value::Tuple(vec![
                    v!("commercial_partner_id"),
                    v!("="),
                    m2o_id_of(&commercial_partner),
                ]));
            } else {
                // If the partner id is not set, we can't compute the sequence, so we force a sequence reset.
                domain.push(Value::Tuple(vec![Value::Int(0), v!("="), Value::Int(1)]));
            }
        }
        // Python: `reference_move_name = self.sudo().search(domain + [('date', '<=', self.date)], order='date desc', limit=1).name`
        let mut reference_domain = domain.clone();
        reference_domain.push(Value::Tuple(vec![v!("date"), v!("<="), move_date.clone()]));
        let mut reference_move_name = recs
            .sudo(true)
            .search(&Value::from_vec(reference_domain), 0, Some(1), Some("date desc"))
            .await?
            .get("name")
            .await?;
        if !reference_move_name.is_truthy() {
            reference_move_name = recs
                .sudo(true)
                .search(&Value::from_vec(domain), 0, Some(1), Some("date asc"))
                .await?
                .get("name")
                .await?;
        }
        // Python: `sequence_number_reset = self._deduce_sequence_number_reset(reference_move_name)`
        // (sequence.mixin, unit account-mdl-res_currency)
        let sequence_number_reset = ret_value(
            recs.call("_deduce_sequence_number_reset", &[reference_move_name], &Object::new()).await?,
            "sequence.mixin._deduce_sequence_number_reset",
        )?
        .to_string();
        // Python: `date_start, date_end, *_ = self._get_sequence_date_range(sequence_number_reset)`
        let (date_start, date_end, _forced_start, _forced_end) =
            get_sequence_date_range_impl(recs, &sequence_number_reset).await?;
        condition = SQL::format(
            "%s AND date BETWEEN %s AND %s",
            [
                SqlArg::Sql(condition),
                SqlArg::Value(Value::Date(date_start)),
                SqlArg::Value(Value::Date(date_end)),
            ],
        )?;

        // Some regex are catching more sequence formats than we want, so we
        // need to exclude them (the table of the Python comment).
        // Python: `anti_regex = self._make_regex_non_capturing(
        //              self._sequence_monthly_regex.split('(?P<seq>')[0]) + '$'`
        let anti_regex = if sequence_number_reset == "year" || sequence_number_reset == "year_range" {
            let monthly = sequence_monthly_regex(recs).await?;
            let prefix = monthly.split("(?P<seq>").next().unwrap_or("").to_string();
            Some(format!(
                "{}$",
                ret_value(
                    recs.call("_make_regex_non_capturing", &[Value::from(prefix.as_str())], &Object::new()).await?,
                    "sequence.mixin._make_regex_non_capturing",
                )?
                .to_string()
            ))
        } else if sequence_number_reset == "never" {
            // Excluding yearly will also exclude "monthly", "year range" and
            // "year range monthly"
            let yearly = sequence_yearly_regex(recs).await?;
            let prefix = yearly.split("(?P<seq>").next().unwrap_or("").to_string();
            Some(format!(
                "{}$",
                ret_value(
                    recs.call("_make_regex_non_capturing", &[Value::from(prefix.as_str())], &Object::new()).await?,
                    "sequence.mixin._make_regex_non_capturing",
                )?
                .to_string()
            ))
        } else {
            None
        };
        // Python: `if anti_regex and not self.journal_id.sequence_override_regex
        //            and not self.env.context.get('no_anti_regex'):`
        let override_regex_set = journal.get("sequence_override_regex").await?.is_truthy();
        if let Some(anti_regex) = anti_regex.filter(|_regex| !override_regex_set) {
            if !recs.env().context().get("no_anti_regex").map(Value::is_truthy).unwrap_or(false) {
                condition = SQL::format(
                    "%s AND sequence_prefix !~ %s",
                    [SqlArg::Sql(condition), SqlArg::Value(Value::from(anti_regex))],
                )?;
            }
        }
    }

    // Python: `if self.journal_id.refund_sequence:`
    if journal.get("refund_sequence").await?.is_truthy() {
        let is_refund = ret_value(recs.call("is_refund", &[], &Object::new()).await?, "is_refund")?;
        if is_refund.is_truthy() {
            condition = SQL::format(
                "%s AND move_type IN ('out_refund', 'in_refund')",
                [SqlArg::Sql(condition)],
            )?;
        } else {
            condition = SQL::format(
                "%s AND move_type NOT IN ('out_refund', 'in_refund')",
                [SqlArg::Sql(condition)],
            )?;
        }
    } else if journal.get("payment_sequence").await?.is_truthy() {
        if is_payment {
            condition = SQL::format("%s AND origin_payment_id IS NOT NULL", [SqlArg::Sql(condition)])?;
        } else {
            condition = SQL::format("%s AND origin_payment_id IS NULL", [SqlArg::Sql(condition)])?;
        }
    }

    // Python: `if self.journal_id.is_self_billing:`
    if journal.get("is_self_billing").await?.is_truthy() {
        let partner = recs.recs("partner_id").await?;
        if !partner.is_empty() {
            let commercial_partner = partner.recs("commercial_partner_id").await?;
            condition = SQL::format(
                "%s AND commercial_partner_id = %s",
                [SqlArg::Sql(condition), SqlArg::Value(m2o_id_of(&commercial_partner))],
            )?;
        } else {
            return SQL::new("FALSE");
        }
    }
    Ok(condition)
}

odoo_orm::method! {
    /// `_get_sequence_date_info()` (account_move.py:4428): the year part of
    /// the sequence, the move date and whether the fiscal year is staggered.
    /// Returns `(year_part, move_date, is_staggered_year)`.
    pub(crate) async fn _get_sequence_date_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let (year_part, move_date, is_staggered_year) = get_sequence_date_info_impl(recs).await?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from(year_part),
            Value::Date(move_date),
            Value::from(is_staggered_year),
        ])))
    }
}

/// `_get_sequence_date_info()` (account_move.py:4428): the ported logic.
pub(crate) async fn get_sequence_date_info_impl(recs: &Records) -> OdooResult<(String, NaiveDate, bool)> {
    recs.ensure_one()?;
    // Python: `move_date = self.date or self.invoice_date or fields.Date.context_today(self)`
    let date = recs.get("date").await?;
    let invoice_date = recs.get("invoice_date").await?;
    let move_date = if date.is_truthy() {
        date.as_date()
    } else if invoice_date.is_truthy() {
        invoice_date.as_date()
    } else {
        Some(date_context_today(recs, None).await?)
    }
    .ok_or_else(|| OdooError::internal("the move date must be a date"))?;
    // Python: `year_part = "%04d" % move_date.year`
    let mut year_part = format!("{:04}", move_date.year());
    // Python: `fiscalyear_dates = self.env.company.compute_fiscalyear_dates(self.date)`
    let fiscalyear_dates = ret_value(
        recs.env()
            .company()
            .await?
            .call("compute_fiscalyear_dates", &[date.clone()], &Object::new())
            .await?,
        "res.company.compute_fiscalyear_dates",
    )?;
    let fiscalyear_dates = fiscalyear_dates
        .as_object()
        .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates did not return a dict"))?;
    let date_from = fiscalyear_dates
        .get("date_from")
        .and_then(Value::as_date)
        .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates['date_from'] must be a date"))?;
    let date_to = fiscalyear_dates
        .get("date_to")
        .and_then(Value::as_date)
        .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates['date_to'] must be a date"))?;
    let is_staggered_year = date_from.year() != date_to.year();
    if is_staggered_year {
        // Python: `year_part = "%s-%s" % (date_from.strftime('%y'), date_to.strftime('%y'))`
        year_part = format!("{:02}-{:02}", date_from.year() % 100, date_to.year() % 100);
    }
    Ok((year_part, move_date, is_staggered_year))
}

odoo_orm::method! {
    /// `_get_starting_sequence()` (account_move.py:4441): EXTENDS account
    /// sequence.mixin — the sequence the numbering starts from.
    pub(crate) async fn _get_starting_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        let (year_part, move_date, is_staggered_year) = get_sequence_date_info_impl(recs).await?;
        let journal = recs.recs("journal_id").await?;
        let journal_type = journal.get("type").await?.to_string();
        // Arbitrarily use annual sequence for sales documents, but monthly
        // sequence for other documents
        let starting_sequence;
        if matches!(journal_type.as_str(), "sale" | "bank" | "cash" | "credit") {
            // We reduce short code to 4 characters (0000) in case of staggered
            // year to avoid too long sequences (see Indian GST rule 46(b) for
            // example). Note that it's already the case for monthly sequences.
            let zeros = if is_staggered_year { "0000" } else { "00000" };
            starting_sequence = format!(
                "{}/{}/{}",
                journal.get("code").await?.to_string(),
                year_part,
                zeros,
            );
        } else if journal.get("is_self_billing").await?.is_truthy() {
            let partner = recs.recs("partner_id").await?;
            let partner_identifier = if !partner.is_empty() {
                partner.recs("commercial_partner_id").await?.id()?.to_value().to_string()
            } else {
                "[Partner id]".to_string()
            };
            // Python: `partner_identifier.zfill(5)`
            let partner_identifier = format!("{:0>5}", partner_identifier);
            starting_sequence = format!(
                "{}{}/{}/{:02}/0000",
                journal.get("code").await?.to_string(),
                partner_identifier,
                year_part,
                move_date.month(),
            );
        } else {
            starting_sequence = format!(
                "{}/{}/{:02}/0000",
                journal.get("code").await?.to_string(),
                year_part,
                move_date.month(),
            );
        }

        let mut starting_sequence = starting_sequence;
        // Python: `if self.journal_id.refund_sequence and self.is_refund():`
        if journal.get("refund_sequence").await?.is_truthy() {
            let is_refund = ret_value(recs.call("is_refund", &[], &Object::new()).await?, "is_refund")?;
            if is_refund.is_truthy() {
                starting_sequence = format!("R{starting_sequence}");
            }
        }
        // Python: `if self.journal_id.payment_sequence and self.origin_payment_id
        //            or self.env.context.get('is_payment'):` — `and` binds
        // tighter than `or`
        let payment_prefixed = (journal.get("payment_sequence").await?.is_truthy()
            && !recs.recs("origin_payment_id").await?.is_empty())
            || recs.env().context().get("is_payment").map(Value::is_truthy).unwrap_or(false);
        if payment_prefixed {
            starting_sequence = format!("P{starting_sequence}");
        }
        Ok(Ret::Value(Value::from(starting_sequence)))
    }
}

odoo_orm::method! {
    /// `_get_sequence_date_range(reset)` (account_move.py:4471): the date
    /// range the sequence numbers reset on, for the fiscal-year ranges of the
    /// account module. Returns `(date_start, date_end, forced_year_start,
    /// forced_year_end)` — the forced years are the year integers of the
    /// fiscal year, `None` for the plain `year_range` reset (the shapes of
    /// the Python returns).
    pub(crate) async fn _get_sequence_date_range(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let reset: String = p.get("reset", String::new())?;
        p.done()?;
        let (start, end, forced_start, forced_end) = get_sequence_date_range_impl(recs, &reset).await?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::Date(start),
            Value::Date(end),
            forced_start.map(Value::Int).unwrap_or(null),
            forced_end.map(Value::Int).unwrap_or(null),
        ])))
    }
}

/// `_get_sequence_date_range(reset)` (account_move.py:4471): the ported
/// logic. The resets the account module does not override fall through to
/// `sequence.mixin` (unit account-mdl-res_currency, ported in this crate).
pub(crate) async fn get_sequence_date_range_impl(
    recs: &Records,
    reset: &str,
) -> OdooResult<(NaiveDate, NaiveDate, Option<i64>, Option<i64>)> {
    if reset != "year_range" && reset != "year_range_month" {
        // Python: `return super()._get_sequence_date_range(reset)` — the
        // `sequence.mixin` implementation (no forced years).
        let (start, end) =
            crate::models::res_currency::sequence_methods::sequence_date_range_mixin_impl(recs, reset).await?;
        return Ok((start, end, None, None));
    }
    // Python: `fiscalyear_dates = self.env.company.compute_fiscalyear_dates(self.date)`
    let date = recs.get("date").await?;
    let fiscalyear_dates = ret_value(
        recs.env()
            .company()
            .await?
            .call("compute_fiscalyear_dates", &[date.clone()], &Object::new())
            .await?,
        "res.company.compute_fiscalyear_dates",
    )?;
    let fiscalyear_dates = fiscalyear_dates
        .as_object()
        .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates did not return a dict"))?;
    let date_start = fiscalyear_dates
        .get("date_from")
        .and_then(Value::as_date)
        .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates['date_from'] must be a date"))?;
    let date_end = fiscalyear_dates
        .get("date_to")
        .and_then(Value::as_date)
        .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates['date_to'] must be a date"))?;
    let fiscalyear_last_day = date_end.day();
    let fiscalyear_last_month = date_end.month();
    if reset == "year_range" {
        // Python: `return (date_start, date_end) + (None, None)`
        return Ok((date_start, date_end, None, None));
    }
    // Python: `forced_year_range = (date_start.year, date_end.year)`
    let forced_year_range = (date_start.year(), date_end.year());
    // Python: `month_range = date_utils.get_month(self.date)`
    let move_date = date
        .as_date()
        .ok_or_else(|| OdooError::internal("the move date must be a date"))?;
    let (month_start, month_end) = get_month(move_date)?;
    // Python: `fiscalyear_last_month_max_day = calendar.monthrange(self.date.year, fiscalyear_last_month)[1]`
    let fiscalyear_last_month_max_day = month_days(move_date.year(), fiscalyear_last_month).day();
    // We need to truncate the month if:
    // - the fiscal year does not end on the last day of the month
    // - and the move date is part of that month
    // The sequence date range will be something like 2020-11-01 to
    // 2020-11-30. But the sequence should be 2019-2020/11/0001 (or
    // 2020-2021/11/0001), not 2020-2020/11/0001.
    if fiscalyear_last_day < fiscalyear_last_month_max_day && fiscalyear_last_month == move_date.month() {
        if move_date.day() <= fiscalyear_last_day {
            let truncated_end =
                month_end.with_day(fiscalyear_last_day).ok_or_else(|| OdooError::internal("cannot build the truncated month end"))?;
            Ok((
                month_start,
                truncated_end,
                Some(forced_year_range.0 as i64),
                Some(forced_year_range.1 as i64),
            ))
        } else {
            let truncated_start = month_start
                .with_day(fiscalyear_last_day + 1)
                .ok_or_else(|| OdooError::internal("cannot build the truncated month start"))?;
            Ok((
                truncated_start,
                month_end,
                Some(forced_year_range.0 as i64),
                Some(forced_year_range.1 as i64),
            ))
        }
    } else {
        // Python: `return month_range + forced_year_range`
        Ok((month_start, month_end, Some(forced_year_range.0 as i64), Some(forced_year_range.1 as i64)))
    }
}
// ---------------------------------------------------------------------------
// Tests: the `calendar.monthrange` equivalent of `_get_sequence_date_range`
// (account_move.py:4485).
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_month_days_matches_calendar_monthrange() {
        // Python: calendar.monthrange(2024, 2)[1] == 29 (a leap year)
        assert_eq!(month_days(2024, 2).day(), 29);
        assert_eq!(month_days(2023, 2).day(), 28);
        assert_eq!(month_days(2024, 12).day(), 31);
        assert_eq!(month_days(2024, 4).day(), 30);
        assert_eq!(month_days(2024, 1).day(), 31);
    }
}
