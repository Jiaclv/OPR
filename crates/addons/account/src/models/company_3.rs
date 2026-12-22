//! Port of `odoo/addons/account/models/company.py` lines 1543-1646 (unit
//! account-mdl-company_3): the tail of the `ResCompany` class — the
//! continental perpetual stock-variation computation and the closing-move
//! helpers.
//!
//! The Python class statement (`_name = 'res.company'` with `_inherit =
//! ['res.company', 'mail.thread']`) is at company.py:73, inside the range of
//! unit account-mdl-company_2 (`company_2.rs`); the defining fields and the
//! bulk of the methods live there, and the base columns of `res.company` come
//! from the base addon (unit base-res-company). This unit is therefore a pure
//! extension (`ModelMeta::extending`) carrying only the methods whose `def`
//! lies in lines 1543-1646.
//!
//! Cross-unit and cross-model calls go through dynamic `recs.call(..)` /
//! `recs.model(..).call(..)` (contract §13): `_get_extra_balance` and
//! `get_inventory_accounting_value` are unit account-mdl-company_2 methods,
//! `compute_fiscalyear_dates` is company.py:1271 (also company_2) and
//! `_get_company_today` comes from the `resource` addon — all resolved through
//! the method chain at run time, so the `stock_account` overrides of these
//! hooks keep working.

use std::sync::Arc;

use chrono::NaiveTime;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// Small shared helpers of the unit (the dynamic-call plumbing; the same
// helpers exist in company_2/util.rs and the other account units — see the
// status file, "For the integrator").
// ---------------------------------------------------------------------------

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`; a recordset result is an internal error — a
/// `Records` cannot be stored in a `Value`, contract §14).
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a dynamic call returned.
fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// `currency.is_zero(amount)` on a `res.currency` recordset (the dynamic call
/// of company.py:1581).
async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    Ok(ret_value(
        currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?,
        "res.currency.is_zero",
    )?
    .is_truthy())
}

/// The float of an id-keyed object (`map.get(account, 0)` / `.get(account.id, 0)`
/// in Python — the port's account-keyed dicts travel as objects keyed by
/// account id, contract §13).
fn map_f64(map: &Value, account_id: i64) -> f64 {
    map.as_object()
        .and_then(|object| object.get(&account_id.to_string()))
        .and_then(Value::to_f64)
        .unwrap_or(0.0)
}

// ---------------------------------------------------------------------------
// The methods of the tail, in the Python file order.
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_continental_realtime_variation_vals(self, at_date=None,
    /// extra_aml_vals_list=None)` (company.py:1543): In continental perpetual
    /// the inventory variation is never posted. This method compute the
    /// variation for a period and post it.
    ///
    /// The dicts Python keys by account recordsets travel as objects keyed by
    /// account id (contract §13).
    pub async fn _get_continental_realtime_variation_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let at_date: Value = p.get("at_date", Value::Bool(false))?;
        let extra_aml_vals_list: Value = p.get("extra_aml_vals_list", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;

        // `extra_balance = self._get_extra_balance(extra_aml_vals_list)` (the
        // port's `_get_extra_balance` keys its object by account id)
        let extra_balance = ret_value(
            recs.call("_get_extra_balance", &[extra_aml_vals_list.clone()], &Object::new()).await?,
            "_get_extra_balance",
        )?;

        // `fiscal_year_date_from = self.compute_fiscalyear_dates(
        //     self._get_company_today())['date_from']` (Python: KeyError when
        // the key is missing — the port an internal error)
        let today = ret_value(
            recs.call("_get_company_today", &[], &Object::new()).await?,
            "_get_company_today",
        )?;
        let fiscal_year_dates = ret_value(
            recs.call("compute_fiscalyear_dates", &[today], &Object::new()).await?,
            "compute_fiscalyear_dates",
        )?;
        let fiscal_year_date_from = fiscal_year_dates
            .get("date_from")
            .and_then(Value::as_date)
            .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates did not return a 'date_from' date"))?;

        let mut amls_vals_list: Vec<Value> = Vec::new();
        // `accounting_data_today = self.get_inventory_accounting_value()`
        let accounting_data_today = ret_value(
            recs.call("get_inventory_accounting_value", &[], &Object::new()).await?,
            "get_inventory_accounting_value",
        )?;
        // `accounting_data_last_period =
        //     self.get_inventory_accounting_value(at_date=fiscal_year_date_from)`
        let accounting_data_last_period = ret_value(
            recs
                .call(
                    "get_inventory_accounting_value",
                    &[],
                    &vals! {"at_date": Value::Date(fiscal_year_date_from)},
                )
                .await?,
            "get_inventory_accounting_value",
        )?;

        // `accounts = [
        //     account for account in
        //         accounting_data_today.keys() | accounting_data_last_period.keys()
        //     if account.account_stock_variation_id and account.account_stock_expense_id
        // ]` — the union of the account ids, first-seen order.
        let account_model = recs.model("account.account");
        let mut account_ids: Vec<i64> = Vec::new();
        for data in [&accounting_data_today, &accounting_data_last_period] {
            for key in data.as_object().into_iter().flat_map(Object::keys) {
                if let Ok(id) = key.parse::<i64>() {
                    if !account_ids.contains(&id) {
                        account_ids.push(id);
                    }
                }
            }
        }
        let mut accounts: Vec<i64> = Vec::new();
        for account_id in &account_ids {
            let account = account_model.browse(vec![Id::Db(*account_id)]);
            let variation = account.get("account_stock_variation_id").await?;
            let expense = account.get("account_stock_expense_id").await?;
            if variation.is_truthy() && expense.is_truthy() {
                accounts.push(*account_id);
            }
        }

        // `variation_accounts = self.env['account.account'].union(
        //     [account.account_stock_variation_id for account in accounts])`
        let mut variations: Vec<Records> = Vec::new();
        for account_id in &accounts {
            let account = account_model.browse(vec![Id::Db(*account_id)]);
            let variation_id = account.get("account_stock_variation_id").await?;
            variations.push(account_model.browse(vec![Id::Db(variation_id.as_i64().unwrap_or_default())]));
        }
        let variation_accounts = account_model.union(variations)?;

        // `current_balance_domain = Domain([...])`
        let mut current_balance_domain = v!([
            v!(["account_id", "in", Value::from_vec(variation_accounts.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>())]),
            v!(["company_id", "=", recs.id()?.to_value()]),
            v!(["parent_state", "=", "posted"]),
        ]);
        if at_date.is_truthy() {
            // `current_balance_domain &= Domain([('date', '<=', at_date)])` —
            // the conjunction of two domain lists is their concatenation.
            let mut leaves = current_balance_domain.as_slice().unwrap_or_default().to_vec();
            leaves.push(v!(["date", "<=", at_date.clone()]));
            current_balance_domain = Value::from_vec(leaves);
        }
        // `existing_balance_by_account = dict(self.env['account.move.line']._read_group(
        //     current_balance_domain, ['account_id'], ['balance:sum']))` — the
        // port's `_read_group` carries the relational groupby values as ids
        // (Python keys by recordsets).
        let rows = recs
            .model("account.move.line")
            ._read_group(
                &current_balance_domain,
                &["account_id".to_string()],
                &["balance:sum".to_string()],
                &[],
                0,
                None,
                None,
            )
            .await?;
        let mut existing_balance_by_account: Object = Object::new();
        for row in &rows {
            if let Some(items) = row.as_slice() {
                if let (Some(account_id), Some(balance)) =
                    (items.first().and_then(Value::as_i64), items.get(1).and_then(Value::to_f64))
                {
                    existing_balance_by_account.insert(account_id.to_string(), Value::from(balance));
                }
            }
        }

        let company_currency = recs.recs("currency_id").await?;
        for account_id in &accounts {
            let account = account_model.browse(vec![Id::Db(*account_id)]);
            let variation_acc = account.get("account_stock_variation_id").await?;
            let expense_acc = account.get("account_stock_expense_id").await?;

            let balance_today = map_f64(&accounting_data_today, *account_id) - map_f64(&extra_balance, *account_id);
            let balance_last_period = map_f64(&accounting_data_last_period, *account_id);
            let mut balance_over_period = balance_today - balance_last_period;
            // `balance_over_period += existing_balance_by_account.get(variation_acc, 0)`
            balance_over_period += existing_balance_by_account
                .get(&variation_acc.as_i64().unwrap_or_default().to_string())
                .and_then(Value::to_f64)
                .unwrap_or(0.0);

            if currency_is_zero(&company_currency, balance_over_period).await? {
                continue;
            }

            // `amls_vals = self._prepare_inventory_aml_vals(
            //     expense_acc, variation_acc, balance_over_period,
            //     _('Closing: Stock Variation Over Period'))` — the accounts
            // travel as the id values the dynamic calls carry, and `_()`
            // keeps the English source term (the port's translations are
            // data; `env.translate` is not wired yet).
            let amls_vals = ret_value(
                recs
                    .call(
                        "_prepare_inventory_aml_vals",
                        &[
                            expense_acc,
                            variation_acc,
                            Value::from(balance_over_period),
                            Value::from("Closing: Stock Variation Over Period"),
                        ],
                        &Object::new(),
                    )
                    .await?,
                "_prepare_inventory_aml_vals",
            )?;
            amls_vals_list.extend(amls_vals.as_slice().map(<[Value]>::to_vec).unwrap_or_default());
        }

        Ok(Ret::Value(Value::from_vec(amls_vals_list)))
    }
}

odoo_orm::method! {
    /// `_prepare_inventory_aml_vals(self, debit_acc, credit_acc, balance, ref)`
    /// (company.py:1594): the two opposite move lines of an inventory
    /// variation. The accounts travel as the id values the dynamic calls
    /// carry (Python reads `.id`; an empty recordset gives the falsy `False`).
    pub async fn _prepare_inventory_aml_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let debit_acc: Value = p.get("debit_acc", Value::Bool(false))?;
        let credit_acc: Value = p.get("credit_acc", Value::Bool(false))?;
        let balance: f64 = p.get("balance", 0.0f64)?;
        let ref_: String = p.get("ref", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([
            v!({"account_id": credit_acc, "name": ref_.as_str(), "balance": -balance}),
            v!({"account_id": debit_acc, "name": ref_.as_str(), "balance": balance}),
        ])))
    }
}

odoo_orm::method! {
    /// `use_stock_account(self)` (company.py:1605): whether real/physical
    /// stock valuation is available (independent of the accounting data). Not
    /// applicable without the stock module. Overridden by `stock_account`.
    pub async fn use_stock_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// `_get_closing_move_extra_aml_vals(self, at_date)` (company.py:1611):
    /// extra debit/credit vals already accounted for elsewhere, to pass along
    /// to the stock variation computations so they aren't double-counted
    /// (e.g. location-to-location reclassification entries). Not applicable
    /// without the stock module. Overridden by `stock_account`.
    pub async fn _get_closing_move_extra_aml_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _at_date: Value = p.get("at_date", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

odoo_orm::method! {
    /// `_get_closing_move_extra_vals(self, at_date)` (company.py:1618): extra
    /// values for the closing move. Not applicable without the stock module.
    /// Overridden by `stock_account`.
    pub async fn _get_closing_move_extra_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _at_date: Value = p.get("at_date", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!({})))
    }
}

odoo_orm::method! {
    /// `_get_closing_date_field(self)` (company.py:1623): name of the field
    /// on the closing move holding its date. Overridden by `stock_account`,
    /// which needs the exact instant (`closing_datetime`) rather than just
    /// the day (`date`).
    pub async fn _get_closing_date_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!("date")))
    }
}

odoo_orm::method! {
    /// `_get_last_closing_move(self)` (company.py:1629): the last posted
    /// inventory-closing move of the company.
    pub async fn _get_last_closing_move(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `date_field = self._get_closing_date_field()`
        let date_field = ret_value(
            recs.call("_get_closing_date_field", &[], &Object::new()).await?,
            "_get_closing_date_field",
        )?
        .to_string();
        // self.env['account.move'].search_fetch([
        //     ('inventory_closing', '=', True),
        //     ('state', '=', 'posted'),
        //     ('company_id', '=', self.id),
        // ], [date_field], limit=1, order=f'{date_field} desc, id desc')
        let order = format!("{date_field} desc, id desc");
        let moves = recs
            .model("account.move")
            .search_fetch(
                &v!([
                    v!(["inventory_closing", "=", true]),
                    v!(["state", "=", "posted"]),
                    v!(["company_id", "=", recs.id()?.to_value()]),
                ]),
                Some(&[date_field.as_str()]),
                0,
                Some(1),
                Some(&order),
            )
            .await?;
        Ok(Ret::Records(moves))
    }
}

odoo_orm::method! {
    /// `_get_last_closing_date(self)` (company.py:1638): the date of the last
    /// closing move. Approximated to the last moment of the day: comparing
    /// dates is enough here.
    pub async fn _get_last_closing_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `closing = self._get_last_closing_move()`
        let closing = ret_records(
            recs.call("_get_last_closing_move", &[], &Object::new()).await?,
            "_get_last_closing_move",
        )?;
        if closing.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // `value = closing[self._get_closing_date_field()]`
        let date_field = ret_value(
            recs.call("_get_closing_date_field", &[], &Object::new()).await?,
            "_get_closing_date_field",
        )?
        .to_string();
        let value = closing.get(&date_field).await?;
        // `if isinstance(value, datetime): return value`
        if let Some(datetime) = value.as_datetime() {
            return Ok(Ret::Value(Value::Datetime(datetime)));
        }
        // `return datetime.combine(value, time.max)` — the last moment of the
        // day (23:59:59.999999); Python raises TypeError on a non-date value.
        let date = value.as_date().ok_or_else(|| {
            OdooError::internal(format!(
                "the closing date field {date_field:?} holds neither a datetime nor a date (Python: TypeError)"
            ))
        })?;
        Ok(Ret::Value(Value::Datetime(
            date.and_time(NaiveTime::from_hms_micro_opt(23, 59, 59, 999_999).expect("time.max")),
        )))
    }
}

// ---------------------------------------------------------------------------
// `ResCompany3` — the pure extension of `res.company` this unit registers.
// ---------------------------------------------------------------------------

/// The tail methods of `res.company` whose `def` lies in lines 1543-1646 of
/// `account/models/company.py`, registered as a pure extension (the Python
/// class carries `_name = _inherit = ['res.company', 'mail.thread']`; the
/// mail.thread inheritance is folded by the integrator — see the status
/// file).
pub struct ResCompany3;

impl ModelDef for ResCompany3 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["res.company"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // lines 1543-1646 declare no field
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_continental_realtime_variation_vals", _get_continental_realtime_variation_vals),
            Method::new("_prepare_inventory_aml_vals", _prepare_inventory_aml_vals),
            Method::new("use_stock_account", use_stock_account),
            Method::new("_get_closing_move_extra_aml_vals", _get_closing_move_extra_aml_vals),
            Method::new("_get_closing_move_extra_vals", _get_closing_move_extra_vals),
            Method::new("_get_closing_date_field", _get_closing_date_field),
            Method::new("_get_last_closing_move", _get_last_closing_move),
            Method::new("_get_last_closing_date", _get_last_closing_date),
        ]
    }
}

/// The model classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResCompany3)]
}

// ---------------------------------------------------------------------------
// Tests (the fixtures below use a null-cursor environment; the cross-unit
// methods `_get_extra_balance`, `compute_fiscalyear_dates`,
// `_get_company_today`, `get_inventory_accounting_value` and `is_zero` are
// fakes whose values the Python counterparts of the neighbouring units
// compute).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::collections::HashMap;
    use std::sync::Arc as StdArc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// A field of ``model`` with the attributes the registry composition
    /// computes ([`FieldDef::setup_attrs`]).
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    // -- the fakes of the neighbouring units / addons -----------------------

    odoo_orm::method! {
        /// `_get_company_today` of the fixture (the `resource` addon provides
        /// it): 2024-06-15.
        async fn fake_company_today(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::Date(NaiveDate::from_ymd_opt(2024, 6, 15).unwrap())))
        }
    }

    odoo_orm::method! {
        /// `compute_fiscalyear_dates` of the fixture (company.py:1271, unit
        /// account-mdl-company_2): the year around the date it received.
        async fn fake_fiscalyear_dates(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _current_date = args.first().cloned().unwrap_or(Value::Bool(false));
            Ok(Ret::Value(v!({
                "date_from": Value::Date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()),
                "date_to": Value::Date(NaiveDate::from_ymd_opt(2024, 12, 31).unwrap()),
            })))
        }
    }

    odoo_orm::method! {
        /// `get_inventory_accounting_value` of the fixture (unit
        /// account-mdl-company_2): 100 on account 11, 50 on 12 and 70 on 13
        /// today; 60 on account 11 at the period start.
        async fn fake_inventory_accounting_value(_recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let at_date = kwargs.get("at_date").cloned().unwrap_or(Value::Bool(false));
            let value = if at_date.is_truthy() {
                v!({"11": 60.0})
            } else {
                v!({"11": 100.0, "12": 50.0, "13": 70.0})
            };
            Ok(Ret::Value(value))
        }
    }

    odoo_orm::method! {
        /// `_get_extra_balance` of the fixture (unit account-mdl-company_2):
        /// an extra balance of 10 on account 11.
        async fn fake_extra_balance(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _vals_list = args.first().cloned().unwrap_or(Value::Bool(false));
            Ok(Ret::Value(v!({"11": 10.0})))
        }
    }

    odoo_orm::method! {
        /// `is_zero` of the fixture `res.currency`: never zero, so the
        /// variation loop never skips an account.
        async fn fake_currency_is_zero(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::Bool(false)))
        }
    }

    odoo_orm::method! {
        /// `_get_last_closing_move` of the fixture: the move the test cached
        /// (browse id 7 of `account.move`).
        async fn fake_last_closing_move(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Records(recs.env().model("account.move").browse(Id::Db(7))))
        }
    }

    odoo_orm::method! {
        /// `_get_closing_date_field` of the fixture: `closing_datetime`, like
        /// the `stock_account` override (stock_account/models/res_company.py:73).
        async fn fake_closing_date_field(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!("closing_datetime")))
        }
    }

    /// The fake overrides a test registers in front of this unit's methods
    /// (most-derived first). The `_get_last_closing_move` fake is only for
    /// the `_get_last_closing_date` tests (`company_with(..)`), so that the
    /// real method (and its `ensure_one`) is exercised elsewhere.
    fn fixture_fakes() -> Vec<Method> {
        vec![
            Method::new("_get_company_today", fake_company_today),
            Method::new("compute_fiscalyear_dates", fake_fiscalyear_dates),
            Method::new("get_inventory_accounting_value", fake_inventory_accounting_value),
            Method::new("_get_extra_balance", fake_extra_balance),
        ]
    }

    // -- the fixture registry ------------------------------------------------

    /// The registry of the fixture: `res.company` (this unit's methods behind
    /// the given fakes), `account.account`, `account.move`,
    /// `account.move.line` and `res.currency`, on a null cursor.
    fn registry_with(extra_company_methods: Vec<Method>) -> Registry {
        let mut registry = Registry::init("account_company_tail", Vec::new());

        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), defined("res.company", FieldDef::id()));
        company.fields.insert(
            "currency_id".into(),
            defined("res.company", FieldDef::many2one("currency_id", "res.currency")),
        );
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        // the fakes first (most-derived), then this unit's methods, then the
        // base chains — the order the registry composition would produce
        for method in extra_company_methods {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in ResCompany3.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            company.methods.insert(name, StdArc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.company", StdArc::new(company));

        let mut account = ModelClass::new("account.account", ModelMeta::new("account.account"));
        account.fields.insert("id".into(), defined("account.account", FieldDef::id()));
        account.fields.insert(
            "account_stock_variation_id".into(),
            defined("account.account", FieldDef::many2one("account_stock_variation_id", "account.account")),
        );
        account.fields.insert(
            "account_stock_expense_id".into(),
            defined("account.account", FieldDef::many2one("account_stock_expense_id", "account.account")),
        );
        registry.set_model("account.account", StdArc::new(account));

        let mut move_class = ModelClass::new("account.move", ModelMeta::new("account.move"));
        move_class.fields.insert("id".into(), defined("account.move", FieldDef::id()));
        move_class.fields.insert(
            "inventory_closing".into(),
            defined("account.move", FieldDef::boolean("inventory_closing")),
        );
        move_class.fields.insert("state".into(), defined("account.move", FieldDef::char("state")));
        move_class.fields.insert(
            "company_id".into(),
            defined("account.move", FieldDef::many2one("company_id", "res.company")),
        );
        move_class.fields.insert("date".into(), defined("account.move", FieldDef::date("date")));
        move_class.fields.insert(
            "closing_datetime".into(),
            defined("account.move", FieldDef::datetime("closing_datetime")),
        );
        registry.set_model("account.move", StdArc::new(move_class));

        let mut line = ModelClass::new("account.move.line", ModelMeta::new("account.move.line"));
        line.fields.insert("id".into(), defined("account.move.line", FieldDef::id()));
        line.fields.insert(
            "account_id".into(),
            defined("account.move.line", FieldDef::many2one("account_id", "account.account")),
        );
        line.fields.insert("balance".into(), defined("account.move.line", FieldDef::float("balance")));
        line.fields.insert(
            "parent_state".into(),
            defined("account.move.line", FieldDef::char("parent_state")),
        );
        line.fields.insert(
            "company_id".into(),
            defined("account.move.line", FieldDef::many2one("company_id", "res.company")),
        );
        line.fields.insert("date".into(), defined("account.move.line", FieldDef::date("date")));
        registry.set_model("account.move.line", StdArc::new(line));

        let mut currency = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        currency.fields.insert("id".into(), defined("res.currency", FieldDef::id()));
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        chains
            .entry("is_zero".to_string())
            .or_default()
            .push(Method::new("is_zero", fake_currency_is_zero));
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            currency.methods.insert(name, StdArc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.currency", StdArc::new(currency));

        registry
    }

    /// The company record (id 1) of a null-cursor environment, with its
    /// currency in the cache.
    async fn company_recs() -> Records {
        let env = Environment::null_cursor(StdArc::new(registry_with(fixture_fakes())));
        let company = env.model("res.company").browse(Id::Db(1));
        company.update_cache(vals! {"currency_id": v!(1)}, false).await.unwrap();
        company
    }

    /// The company record with `extra_company_methods` as the most-derived
    /// overrides on `res.company`.
    async fn company_with(extra_company_methods: Vec<Method>) -> Records {
        let env = Environment::null_cursor(StdArc::new(registry_with(extra_company_methods)));
        let company = env.model("res.company").browse(Id::Db(1));
        company.update_cache(vals! {"currency_id": v!(1)}, false).await.unwrap();
        company
    }

    /// The `Value` of a `Ret` known to carry one.
    fn into_value(ret: Ret) -> Value {
        match ret {
            Ret::Value(value) => value,
            Ret::None => Value::Bool(false),
            Ret::Records(recs) => Value::Bool(recs.is_empty()),
        }
    }

    // -- the tests -----------------------------------------------------------

    #[tokio::test]
    async fn test_meta_is_a_pure_extension() {
        let def = ResCompany3;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        // `ModelMeta::extending(&["res.company"])`: no `_name` of its own
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.company".to_string()]);
        // lines 1543-1646 declare no field
        assert!(def.fields().is_empty());
    }

    #[tokio::test]
    async fn test_methods_match_the_python_definitions() {
        let methods = ResCompany3.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_continental_realtime_variation_vals",
                "_prepare_inventory_aml_vals",
                "use_stock_account",
                "_get_closing_move_extra_aml_vals",
                "_get_closing_move_extra_vals",
                "_get_closing_date_field",
                "_get_last_closing_move",
                "_get_last_closing_date",
            ]
        );
    }

    #[tokio::test]
    async fn test_defs_lists_the_extension() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.company".to_string()]);
    }

    #[tokio::test]
    async fn test_prepare_inventory_aml_vals() {
        // company.py:1594-1603: the credit first (negated), then the debit —
        // debit 31, credit 21 here
        let company = company_recs().await;
        let ret = company
            .call(
                "_prepare_inventory_aml_vals",
                &[v!(31), v!(21), Value::from(40.0f64), v!("Closing: Stock Variation Over Period")],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            into_value(ret),
            v!([
                v!({"account_id": 21, "name": "Closing: Stock Variation Over Period", "balance": -40.0}),
                v!({"account_id": 31, "name": "Closing: Stock Variation Over Period", "balance": 40.0}),
            ])
        );
    }

    #[tokio::test]
    async fn test_use_stock_account_and_closing_hooks() {
        // company.py:1605-1627 — the base hooks `stock_account` overrides
        let company = company_recs().await;
        assert_eq!(into_value(company.call("use_stock_account", &[], &Object::new()).await.unwrap()), Value::Bool(false));
        assert_eq!(
            into_value(company.call("_get_closing_move_extra_aml_vals", &[Value::Bool(false)], &Object::new()).await.unwrap()),
            v!([])
        );
        assert_eq!(
            into_value(company.call("_get_closing_move_extra_vals", &[Value::Bool(false)], &Object::new()).await.unwrap()),
            v!({})
        );
        assert_eq!(into_value(company.call("_get_closing_date_field", &[], &Object::new()).await.unwrap()), v!("date"));
    }

    #[tokio::test]
    async fn test_get_last_closing_move_and_date_without_closing() {
        // no closing move in the (null-cursor) database
        let company = company_recs().await;
        let ret = company.call("_get_last_closing_move", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Records(ref recs) if recs.is_empty()));
        // `_get_last_closing_date` returns False when there is no closing
        assert_eq!(into_value(company.call("_get_last_closing_date", &[], &Object::new()).await.unwrap()), Value::Bool(false));
    }

    #[tokio::test]
    async fn test_get_last_closing_move_needs_one_record() {
        // company.py:1630: `self.ensure_one()`
        let env = Environment::null_cursor(StdArc::new(registry_with(fixture_fakes())));
        let recs = env.model("res.company").browse(vec![Id::Db(1), Id::Db(2)]);
        let error = recs.call("_get_last_closing_move", &[], &Object::new()).await.unwrap_err();
        assert!(!error.is_user_error());
    }

    #[tokio::test]
    async fn test_get_last_closing_date_day_precision() {
        // company.py:1638-1646 with the base `_get_closing_date_field`
        // ('date', a `fields.Date`): `datetime.combine(value, time.max)`
        let company = company_with(vec![Method::new("_get_last_closing_move", fake_last_closing_move)]).await;
        let closing = company.env().model("account.move").browse(Id::Db(7));
        closing.update_cache(vals! {"date": Value::Date(NaiveDate::from_ymd_opt(2024, 5, 5).unwrap())}, false).await.unwrap();
        assert_eq!(
            into_value(company.call("_get_last_closing_date", &[], &Object::new()).await.unwrap()),
            Value::Datetime(NaiveDate::from_ymd_opt(2024, 5, 5).unwrap().and_hms_micro_opt(23, 59, 59, 999_999).unwrap())
        );
    }

    #[tokio::test]
    async fn test_get_last_closing_date_datetime_passthrough() {
        // the `stock_account` override reads `closing_datetime`
        // (a `fields.Datetime`): `isinstance(value, datetime)` → the value
        let company = company_with(vec![
            Method::new("_get_last_closing_move", fake_last_closing_move),
            Method::new("_get_closing_date_field", fake_closing_date_field),
        ])
        .await;
        let closing = company.env().model("account.move").browse(Id::Db(7));
        closing
            .update_cache(
                vals! {"closing_datetime": Value::Datetime(NaiveDate::from_ymd_opt(2024, 5, 5).unwrap().and_hms_micro_opt(12, 30, 0, 0).unwrap())},
                false,
            )
            .await
            .unwrap();
        assert_eq!(
            into_value(company.call("_get_last_closing_date", &[], &Object::new()).await.unwrap()),
            Value::Datetime(NaiveDate::from_ymd_opt(2024, 5, 5).unwrap().and_hms_micro_opt(12, 30, 0, 0).unwrap())
        );
    }

    /// The accounts the fixture's inventory data names, with their variation
    /// and expense accounts in the cache (the null cursor cannot fetch rows,
    /// so every record the method browses must be cached upfront).
    async fn cache_variation_accounts(company: &Records) {
        let account_model = company.env().model("account.account");
        for (id, variation, expense) in [
            (11i64, v!(21), v!(31)),
            (12, v!(22), Value::Bool(false)),
            (13, Value::Bool(false), Value::Bool(false)),
        ] {
            let account = account_model.browse(Id::Db(id));
            account
                .update_cache(vals! {"account_stock_variation_id": variation, "account_stock_expense_id": expense}, false)
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn test_get_continental_realtime_variation_vals() {
        // company.py:1543-1592 — only account 11 has both a variation and an
        // expense account; the period variation is 100 - 10 - 60 + 0 = 30 and
        // the lines credit the variation account (21) and debit the expense
        // account (31) (`_prepare_inventory_aml_vals(expense_acc,
        // variation_acc, ..)` → credit first, negated).
        let company = company_recs().await;
        cache_variation_accounts(&company).await;
        let ret = company
            .call("_get_continental_realtime_variation_vals", &[Value::Bool(false)], &Object::new())
            .await
            .unwrap();
        assert_eq!(
            into_value(ret),
            v!([
                v!({"account_id": 21, "name": "Closing: Stock Variation Over Period", "balance": -30.0}),
                v!({"account_id": 31, "name": "Closing: Stock Variation Over Period", "balance": 30.0}),
            ])
        );
    }

    #[tokio::test]
    async fn test_get_continental_realtime_variation_vals_ensure_one() {
        // company.py:1548 has no ensure_one of its own — but the
        // account-keyed reads below need a single company; the port guards
        // like the sibling methods do (Python: `self.currency_id.is_zero`
        // on a multi-company recordset would read the first record).
        let env = Environment::null_cursor(StdArc::new(registry_with(fixture_fakes())));
        let recs = env.model("res.company").browse(vec![Id::Db(1), Id::Db(2)]);
        assert!(recs.call("_get_continental_realtime_variation_vals", &[Value::Bool(false)], &Object::new()).await.is_err());
    }

    #[tokio::test]
    async fn test_get_continental_realtime_variation_vals_with_at_date() {
        // `if at_date: current_balance_domain &= Domain([('date', '<=', at_date)])`
        // — the leaf is appended and the `_read_group` runs on the null
        // cursor (no rows), so the variation is the same.
        let company = company_recs().await;
        cache_variation_accounts(&company).await;
        let ret = company
            .call("_get_continental_realtime_variation_vals", &[Value::Date(NaiveDate::from_ymd_opt(2024, 3, 31).unwrap())], &Object::new())
            .await
            .unwrap();
        assert_eq!(
            into_value(ret),
            v!([
                v!({"account_id": 21, "name": "Closing: Stock Variation Over Period", "balance": -30.0}),
                v!({"account_id": 31, "name": "Closing: Stock Variation Over Period", "balance": 30.0}),
            ])
        );
    }
}
