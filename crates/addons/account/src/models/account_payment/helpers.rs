//! Port of `odoo/addons/account/models/account_payment.py` lines 242-445:
//! the HELPERS section of `AccountPayment` — the valid account types, the
//! dispatch of the journal items, the AML label hook and the move-line value
//! preparations (unit account-mdl-account_payment).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;
use odoo_tools::sql::{SQL, SqlArg};

use super::{into_value, m2o_id_value, origin_id_of, rec_ids_value_of, ret_records, ret_value};

/// `currency._convert(from_amount=.., to_currency=.., company=.., date=..)`
/// (res_currency.py:359): the dynamic call; the recordset arguments travel as
/// ids, the RPC convention of the dynamic calls.
pub(crate) async fn currency_convert(
    currency: &Records,
    from_amount: f64,
    to_currency: &Records,
    company: &Records,
    date: &Value,
) -> OdooResult<f64> {
    let single_id_or_null = |recs: &Records| -> Value {
        match recs.ids().first().and_then(|id| id.as_i64()) {
            Some(id) => Value::Int(id),
            None => Value::Null,
        }
    };
    let kwargs = vals! {
        "from_amount": from_amount,
        "to_currency": single_id_or_null(to_currency),
        "company": single_id_or_null(company),
        "date": date.clone(),
    };
    let ret = currency.call("_convert", &[], &kwargs).await?;
    ret_value(ret, "currency._convert")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("currency._convert did not return a float"))
}

/// Python `sum(x['amount_currency'] for x in lines)` over a list of vals
/// dicts (the values the callers pass are numbers).
fn sum_of_vals_key(lines: &[Value], key: &str) -> OdooResult<f64> {
    let mut total = 0.0f64;
    for line in lines {
        total += line
            .get(key)
            .and_then(Value::to_f64)
            .ok_or_else(|| OdooError::internal(format!("vals dicts must carry a numeric '{key}'")))?;
    }
    Ok(total)
}

/// Python `sum(recordset.mapped(field))`: the sum of the float values.
pub(crate) fn sum_of(values: &[Value]) -> OdooResult<f64> {
    let mut total = 0.0f64;
    for value in values {
        total += value
            .to_f64()
            .ok_or_else(|| OdooError::internal("sum() of non-numeric values"))?;
    }
    Ok(total)
}

/// `currency.is_zero(amount)` (res_currency.py:321): the dynamic call.
pub(crate) async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    let ret = currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?;
    Ok(ret_value(ret, "currency.is_zero")?.is_truthy())
}

/// Python `''.join(x[1] for x in display_name_list if x[1])`.
fn concat_label_parts(display_name_list: &Value) -> String {
    let mut label = String::new();
    if let Some(items) = display_name_list.as_slice() {
        for item in items {
            if let Some(part) = item.idx(1) {
                if part.is_truthy() {
                    label.push_str(&part.to_string());
                }
            }
        }
    }
    label
}

// ---------------------------------------------------------------------------
// HELPERS (account_payment.py:246-445).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_valid_payment_account_types(self)` (account_payment.py:247)
    /// — `@api.model`.
    pub async fn _get_valid_payment_account_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!(["asset_receivable", "liability_payable"])))
    }
}

odoo_orm::method! {
    /// `_seek_for_lines(self)` (account_payment.py:250): helper used to
    /// dispatch the journal items between:
    /// - The lines using the temporary liquidity account.
    /// - The lines using the counterpart account.
    /// - The lines being the write-off lines.
    /// :return: (liquidity_lines, counterpart_lines, writeoff_lines)
    pub async fn _seek_for_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let (liquidity, counterpart, writeoff) = seek_for_lines_impl(recs).await?;
        // a recordset cannot travel through a `Value`: the tuple carries the
        // ids, the RPC convention (see the status file, Deviations)
        Ok(Ret::Value(Value::Tuple(vec![
            rec_ids_value_of(&liquidity)?,
            rec_ids_value_of(&counterpart)?,
            rec_ids_value_of(&writeoff)?,
        ])))
    }
}

/// The typed body of `_seek_for_lines()`, for the callers inside this unit
/// (the registered method returns the ids of the three recordsets).
pub(crate) async fn seek_for_lines_impl(recs: &Records) -> OdooResult<(Records, Records, Records)> {
    recs.ensure_one()?;
    // Python: `self._get_valid_payment_account_types()` / `self._get_valid_liquidity_accounts()`
    // — virtual calls, like Python's attribute access.
    let valid_account_types = ret_value(
        recs.call("_get_valid_payment_account_types", &[], &Object::new()).await?,
        "_get_valid_payment_account_types",
    )?;
    let valid_liquidity_accounts = ret_records(
        recs.call("_get_valid_liquidity_accounts", &[], &Object::new()).await?,
        "_get_valid_liquidity_accounts",
    )?;

    // Python: `self.move_id.line_ids.grouped(categorize)`
    let types_for_closure = valid_account_types.clone();
    let groups = recs
        .recs("move_id")
        .await?
        .recs("line_ids")
        .await?
        .grouped(|line| {
            let valid_liquidity_accounts = valid_liquidity_accounts.clone();
            let valid_account_types = types_for_closure.clone();
            Box::pin(async move {
                let account = line.recs("account_id").await?;
                if valid_liquidity_accounts.contains(&account)? {
                    return Ok(v!("liquidity"));
                }
                let transfer_account = line.recs("company_id").await?.recs("transfer_account_id").await?;
                let account_type = account.get("account_type").await?;
                let in_valid_types = valid_account_types
                    .as_slice()
                    .map(|items| items.iter().any(|item| item.py_eq(&account_type)))
                    .unwrap_or(false);
                if in_valid_types || account == transfer_account {
                    Ok(v!("counterpart"))
                } else {
                    Ok(v!("writeoff"))
                }
            })
        })
        .await?;
    let empty_aml = recs.model("account.move.line");
    let group_of = |name: &str| -> Records {
        groups
            .iter()
            .find(|(_, (key, _))| key.as_str() == Some(name))
            .map(|(_, (_, recs))| recs.clone())
            .unwrap_or_else(|| empty_aml.clone())
    };
    let (mut liquidity, mut counterpart, mut writeoff) =
        (group_of("liquidity"), group_of("counterpart"), group_of("writeoff"));

    // In some case, there is no liquidity or counterpart line (after changing
    // an outstanding account on the journal for example)
    // In that case, and if there is one writeoff line, we take this line and
    // set it as liquidity/counterpart line
    if writeoff.len() == 1 {
        if liquidity.is_empty() {
            std::mem::swap(&mut liquidity, &mut writeoff);
        } else if counterpart.is_empty() {
            std::mem::swap(&mut counterpart, &mut writeoff);
        }
    }
    Ok((liquidity, counterpart, writeoff))
}

odoo_orm::method! {
    /// `_get_valid_liquidity_accounts(self)` (account_payment.py:280).
    pub async fn _get_valid_liquidity_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Records(get_valid_liquidity_accounts_impl(recs).await?))
    }
}

/// The typed body of `_get_valid_liquidity_accounts()`.
pub(crate) async fn get_valid_liquidity_accounts_impl(recs: &Records) -> OdooResult<Records> {
    recs.ensure_one()?;
    let journal = recs.recs("journal_id").await?;
    let payment_method_line = recs.recs("payment_method_line_id").await?;
    let outstanding_account = recs.recs("outstanding_account_id").await?;
    Ok(journal.recs("default_account_id").await?
        | payment_method_line.recs("payment_account_id").await?
        | journal.recs("inbound_payment_method_line_ids").await?.recs("payment_account_id").await?
        | journal.recs("outbound_payment_method_line_ids").await?.recs("payment_account_id").await?
        | outstanding_account)
}

odoo_orm::method! {
    /// `_valid_payment_states(self)` (account_payment.py:290): this method is
    /// used to know in which edition we are: Community or Enterprise and fetch
    /// the payment states accordingly.
    pub async fn _valid_payment_states(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let in_payment_state = into_value(
            recs.model("account.move").call("_get_invoice_in_payment_state", &[], &Object::new()).await?,
        );
        if in_payment_state == v!("paid") {
            Ok(Ret::Value(v!(["paid", "reconciled"])))
        } else {
            Ok(Ret::Value(v!(["paid"])))
        }
    }
}

odoo_orm::method! {
    /// `_get_aml_default_display_name_list(self)` (account_payment.py:296):
    /// hook allowing custom values when constructing the default label to set
    /// on the journal items.
    ///
    /// :return: A list of terms to concatenate all together. E.g.
    ///     [
    ///         ('label', "Greg's Card"),
    ///         ('sep', ": "),
    ///         ('memo', "New Computer"),
    ///     ]
    pub async fn _get_aml_default_display_name_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let payment_method_line = recs.recs("payment_method_line_id").await?;
        let label = if payment_method_line.is_empty() {
            v!("No Payment Method")
        } else {
            payment_method_line.get("name").await?
        };
        let memo = recs.get("memo").await?;
        if memo.is_truthy() {
            return Ok(Ret::Value(Value::from_vec(vec![
                Value::Tuple(vec![v!("label"), label]),
                Value::Tuple(vec![v!("sep"), v!(": ")]),
                Value::Tuple(vec![v!("memo"), memo]),
            ])));
        }
        Ok(Ret::Value(Value::from_vec(vec![Value::Tuple(vec![v!("label"), label])])))
    }
}

odoo_orm::method! {
    /// `_prepare_move_withholding_lines(self, default_values)` (account_payment.py:319):
    /// the withholding hook — empty in the community module, overridden by the
    /// withholding localizations.
    pub async fn _prepare_move_withholding_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _default_values: Value = p.get("default_values", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!([])))
    }
}

odoo_orm::method! {
    /// `_prepare_move_liquidity_lines(self, default_values)` (account_payment.py:323).
    pub async fn _prepare_move_liquidity_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_values: Value = p.get("default_values", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(prepare_move_liquidity_lines_impl(recs, &default_values).await?))
    }
}

/// The body of `_prepare_move_liquidity_lines()`: the journal item on the
/// outstanding account.
pub(crate) async fn prepare_move_liquidity_lines_impl(recs: &Records, default_values: &Value) -> OdooResult<Value> {
    recs.ensure_one()?;
    let outstanding_account = recs.recs("outstanding_account_id").await?;
    if outstanding_account.is_empty() {
        let payment_method = recs.recs("payment_method_line_id").await?.get("name").await?.to_string();
        let journal = recs.recs("journal_id").await?.get("display_name").await?.to_string();
        return Err(OdooError::user(format!(
            "You can't create a new payment without an outstanding payments/receipts account set \
             either on the company or the {payment_method} payment method in the {journal} journal."
        )));
    }
    Ok(Value::from_vec(vec![Value::Object(vals! {
        "name": default_values.get("name").cloned().unwrap_or(Value::Bool(false)),
        "date_maturity": recs.get("date").await?,
        "partner_id": m2o_id_value(&recs.recs("commercial_partner_id").await?),
        "account_id": m2o_id_value(&outstanding_account),
        "currency_id": m2o_id_value(&recs.recs("currency_id").await?),
        "balance": default_values.get("balance").cloned().unwrap_or(Value::Bool(false)),
        "amount_currency": default_values.get("amount_currency").cloned().unwrap_or(Value::Bool(false)),
    })]))
}

odoo_orm::method! {
    /// `_prepare_move_counterpart_lines(self, default_values)` (account_payment.py:341).
    pub async fn _prepare_move_counterpart_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_values: Value = p.get("default_values", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(prepare_move_counterpart_lines_impl(recs, &default_values).await?))
    }
}

/// The body of `_prepare_move_counterpart_lines()`: the journal item on the
/// destination account.
pub(crate) async fn prepare_move_counterpart_lines_impl(recs: &Records, default_values: &Value) -> OdooResult<Value> {
    recs.ensure_one()?;
    Ok(Value::from_vec(vec![Value::Object(vals! {
        "name": default_values.get("name").cloned().unwrap_or(Value::Bool(false)),
        "date_maturity": recs.get("date").await?,
        "partner_id": m2o_id_value(&recs.recs("commercial_partner_id").await?),
        "account_id": m2o_id_value(&recs.recs("destination_account_id").await?),
        "currency_id": m2o_id_value(&recs.recs("currency_id").await?),
        "balance": default_values.get("balance").cloned().unwrap_or(Value::Bool(false)),
        "amount_currency": default_values.get("amount_currency").cloned().unwrap_or(Value::Bool(false)),
    })]))
}

// `_prepare_move_lines_per_type(self, write_off_line_vals=None, force_balance=None)`
// (account_payment.py:353): prepare the dictionary containing default vals
// for account.move.lines for the current payment.
//
// returns a dictionary of list of python dictionary containing liquidity,
// counterpart and writeoff lines.
//     E.g.
//     {
//         'liquidity_lines': [...],
//         'counterpart_lines': [...],
//         'writeoff_lines': [...],
//     }
odoo_orm::method! {
    /// `_prepare_move_lines_per_type(self, write_off_line_vals=None, force_balance=None)`
    /// (account_payment.py:353): prepare the dictionary containing default vals
    /// for account.move.lines for the current payment.
    ///
    /// returns a dictionary of list of python dictionary containing liquidity,
    /// counterpart and writeoff lines.
    ///     E.g.
    ///     {
    ///         'liquidity_lines': [...],
    ///         'counterpart_lines': [...],
    ///         'writeoff_lines': [...],
    ///     }
    pub async fn _prepare_move_lines_per_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let write_off_line_vals: Option<Value> = p.opt("write_off_line_vals")?;
        let force_balance: Option<f64> = p.opt("force_balance")?;
        p.done()?;
        Ok(Ret::Value(
            prepare_move_lines_per_type_impl(recs, write_off_line_vals.as_ref(), force_balance).await?,
        ))
    }
}

/// The body of `_prepare_move_lines_per_type()`: the dict
/// `{'liquidity_lines': [...], 'counterpart_lines': [...], 'write_off_lines':
/// [...], 'withholding_lines': [...]}` as a `Value::Object`.
pub(crate) async fn prepare_move_lines_per_type_impl(
    recs: &Records,
    write_off_line_vals: Option<&Value>,
    force_balance: Option<f64>,
) -> OdooResult<Value> {
    recs.ensure_one()?;

    // Compute a default label to set on the journal items.
    let line_name = concat_label_parts(
        &ret_value(
            recs.call("_get_aml_default_display_name_list", &[], &Object::new()).await?,
            "_get_aml_default_display_name_list",
        )?,
    );

    // Prepare write-off lines.
    let mut write_off_lines: Vec<Value> = match write_off_line_vals {
        Some(value) if value.is_truthy() => {
            Vec::<Value>::from_value(value).map_err(|_| OdooError::internal("write_off_line_vals must be a list"))?
        }
        _ => Vec::new(),
    };
    let mut write_off_amount_currency = sum_of_vals_key(&write_off_lines, "amount_currency")?;
    let mut write_off_balance = sum_of_vals_key(&write_off_lines, "balance")?;

    // Prepare withholding lines.
    let withholding_lines = ret_value(
        recs.call("_prepare_move_withholding_lines", &[v!({})], &Object::new()).await?,
        "_prepare_move_withholding_lines",
    )?;
    let withholding_lines_vec: Vec<Value> =
        withholding_lines.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
    let withholding_amount_currency = sum_of_vals_key(&withholding_lines_vec, "amount_currency")?;
    let withholding_balance = sum_of_vals_key(&withholding_lines_vec, "balance")?;

    // We don't support to combine 'write_off_lines' and 'withholding_lines'
    // together because the withholding lines are already passed as parameter
    // as write-off lines in '_synchronize_to_moves'.
    if !withholding_lines_vec.is_empty() && !write_off_lines.is_empty() {
        write_off_lines = Vec::new();
        write_off_amount_currency = 0.0;
        write_off_balance = 0.0;
    }

    // Prepare liquidity lines.
    let payment_type = recs.get("payment_type").await?;
    let amount = recs
        .get("amount")
        .await?
        .to_f64()
        .ok_or_else(|| OdooError::internal("payment amount is not a float"))?;
    let mut liquidity_amount_currency = if payment_type == v!("inbound") {
        // Receive money.
        amount
    } else if payment_type == v!("outbound") {
        // Send money.
        -amount
    } else {
        0.0
    };

    let mut liquidity_balance = if write_off_line_vals.map(|v| !v.is_truthy()).unwrap_or(true)
        && force_balance.is_some()
    {
        let sign = if liquidity_amount_currency > 0.0 { 1.0 } else { -1.0 };
        sign * force_balance.unwrap().abs()
    } else {
        currency_convert(
            &recs.recs("currency_id").await?,
            liquidity_amount_currency,
            &recs.recs("company_id").await?.recs("currency_id").await?,
            &recs.recs("company_id").await?,
            &recs.get("date").await?,
        )
        .await?
    };
    liquidity_amount_currency -= withholding_amount_currency;
    liquidity_balance -= withholding_balance;

    let liquidity_lines = ret_value(
        recs.call(
            "_prepare_move_liquidity_lines",
            &[v!({
                "name": line_name.clone(),
                "balance": liquidity_balance,
                "amount_currency": liquidity_amount_currency,
            })],
            &Object::new(),
        )
        .await?,
        "_prepare_move_liquidity_lines",
    )?;

    // Prepare counterpart lines.
    let counterpart_amount_currency =
        -liquidity_amount_currency - write_off_amount_currency - withholding_amount_currency;
    let counterpart_balance = -liquidity_balance - write_off_balance - withholding_balance;
    let counterpart_lines = ret_value(
        recs.call(
            "_prepare_move_counterpart_lines",
            &[v!({
                "name": line_name.clone(),
                "balance": counterpart_balance,
                "amount_currency": counterpart_amount_currency,
            })],
            &Object::new(),
        )
        .await?,
        "_prepare_move_counterpart_lines",
    )?;

    Ok(v!({
        "liquidity_lines": liquidity_lines,
        "counterpart_lines": counterpart_lines,
        "write_off_lines": Value::from_vec(write_off_lines),
        "withholding_lines": Value::from_vec(withholding_lines_vec),
    }))
}

odoo_orm::method! {
    /// `_prepare_move_line_default_vals(self, write_off_line_vals=None, force_balance=None)`
    /// (account_payment.py:430): prepare the dictionary to create the default
    /// account.move.lines for the current payment.
    /// :param write_off_line_vals: Optional list of dictionaries to create a
    ///     write-off account.move.line easily containing:
    ///     * amount:       The amount to be added to the counterpart amount.
    ///     * name:         The label to set on the line.
    ///     * account_id:   The account on which create the write-off.
    /// :param force_balance: Optional balance.
    /// :return: A list of python dictionary to be passed to the
    ///     account.move.line's 'create' method.
    pub async fn _prepare_move_line_default_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let write_off_line_vals: Option<Value> = p.opt("write_off_line_vals")?;
        let force_balance: Option<f64> = p.opt("force_balance")?;
        p.done()?;
        Ok(Ret::Value(
            prepare_move_line_default_vals_impl(recs, write_off_line_vals.as_ref(), force_balance).await?,
        ))
    }
}

/// The body of `_prepare_move_line_default_vals()`: the values of
/// `_prepare_move_lines_per_type()` flattened in the dict order.
pub(crate) async fn prepare_move_line_default_vals_impl(
    recs: &Records,
    write_off_line_vals: Option<&Value>,
    force_balance: Option<f64>,
) -> OdooResult<Value> {
    recs.ensure_one()?;
    let line_vals_per_type = prepare_move_lines_per_type_impl(recs, write_off_line_vals, force_balance).await?;
    let mut line_vals: Vec<Value> = Vec::new();
    if let Some(dict) = line_vals_per_type.as_object() {
        for (_, sub_line_vals) in dict.iter() {
            if let Some(items) = sub_line_vals.as_slice() {
                line_vals.extend(items.iter().cloned());
            }
        }
    }
    Ok(Value::from_vec(line_vals))
}

// ---------------------------------------------------------------------------
// `_fetch_duplicate_reference` (account_payment.py:865).
// ---------------------------------------------------------------------------

/// The body of `_fetch_duplicate_reference(matching_states)`: retrieve move
/// ids for possible duplicates of payments, as a map from the payment id to
/// the recordset of its duplicates (Python returns a dict; the port keeps the
/// pairs in an ordered `Vec` — a `Records` cannot be stored in a `Value`).
pub(crate) async fn fetch_duplicate_reference_impl(
    recs: &Records,
    matching_states: &Value,
) -> OdooResult<Vec<(i64, Records)>> {
    // Does not perform unnecessary check if partner_id or amount are not set,
    // nor if payment is posted
    let payments = recs
        .filtered(|p| {
            Box::pin(async move {
                let partner = p.recs("partner_id").await?;
                let amount = p.get("amount").await?;
                let state = p.get("state").await?;
                Ok(!partner.is_empty() && amount.is_truthy() && state != v!("paid"))
            })
        })
        .await?;
    if payments.is_empty() {
        return Ok(Vec::new());
    }

    // Update tables involved in the query
    let used_fields = ["company_id", "commercial_partner_id", "date", "state", "amount", "payment_type"];
    recs.flush_model(Some(&used_fields)).await?;

    let mut payment_table_and_alias = SQL::new("account_payment AS payment")?;
    // Python: `if not self[0].id:` — the first record of the original set
    if !recs.at(0)?.id()?.is_truthy() {
        // if record is under creation/edition in UI, safely inject values in
        // the query — necessary since new record aren't searchable in the DB
        // and record in edition aren't up to date yet
        let class = recs.class();
        let mut values: Vec<(String, Value)> = Vec::new();
        for field_name in used_fields {
            let field = class.get_field(field_name)?;
            let raw = recs.get(field_name).await?;
            let converted = field.convert_to_write(&raw, recs).await?;
            values.push((field_name.to_string(), if converted.is_truthy() { converted } else { Value::Null }));
        }
        // The amount total depends on the field line_ids and is calculated
        // upon saving, we needed a way to get it even when the invoices has
        // not been saved yet.
        values.push(("id".to_string(), Value::Int(origin_id_of(recs).unwrap_or(0))));
        // Python: `SQL(', ').join(SQL("%s::%s", value, SQL.identifier(column_type[0])) ...)`
        let mut cast_args: Vec<SqlArg> = Vec::new();
        for (i, (field_name, value)) in values.iter().enumerate() {
            if i > 0 {
                cast_args.push(SqlArg::Sql(SQL::new(", ")?));
            }
            let column_type = recs
                .class()
                .get_field(field_name)?
                .column_type()
                .map(|ct| ct.ident.clone())
                .ok_or_else(|| OdooError::internal(format!("field {field_name} has no column type")))?;
            cast_args.push(SqlArg::Sql(SQL::format(
                "%s::%s",
                [SqlArg::Value(value.clone()), SqlArg::Sql(SQL::identifier(&column_type)?)],
            )?));
        }
        let casted_values = SQL::new(", ")?.join(cast_args)?;
        let mut column_args: Vec<SqlArg> = Vec::new();
        for (i, (field_name, _)) in values.iter().enumerate() {
            if i > 0 {
                column_args.push(SqlArg::Sql(SQL::new(", ")?));
            }
            column_args.push(SqlArg::Sql(SQL::identifier(field_name)?));
        }
        let column_names = SQL::new(", ")?.join(column_args)?;
        payment_table_and_alias = SQL::format(
            "(VALUES (%s)) AS payment(%s)",
            [SqlArg::Sql(casted_values), SqlArg::Sql(column_names)],
        )?;
    }

    // Python names the three placeholders; the port splices them positionally
    // (`%(payment_table_and_alias)s`, `%(matching_states)s`, `%(payments)s`).
    let payments_ids = {
        let ids = super::ids_list_value_of(&payments);
        if ids.is_empty() {
            vec![v!(0)]
        } else {
            ids
        }
    };
    let matching_states_tuple =
        Value::Tuple(matching_states.as_slice().map(<[Value]>::to_vec).unwrap_or_default());
    let query = SQL::format(
        "
            SELECT payment.id AS payment_id,
                   ARRAY_AGG(DISTINCT duplicate_payment.id) AS duplicate_payment_ids
              FROM %s
              JOIN account_payment AS duplicate_payment ON payment.id != duplicate_payment.id
                                                       AND payment.company_id = duplicate_payment.company_id
                                                       AND payment.commercial_partner_id = duplicate_payment.commercial_partner_id
                                                       AND payment.date = duplicate_payment.date
                                                       AND payment.payment_type = duplicate_payment.payment_type
                                                       AND payment.amount = duplicate_payment.amount
                                                       AND duplicate_payment.state IN %s
             WHERE payment.id = ANY(%s)
          GROUP BY payment.id
        ",
        [
            SqlArg::Sql(payment_table_and_alias),
            SqlArg::Value(matching_states_tuple),
            SqlArg::Value(Value::from_vec(payments_ids)),
        ],
    )?;

    let mut result = Vec::new();
    for row in recs.env().execute_query(&query).await? {
        let payment_id = row
            .first()
            .and_then(Value::to_i64)
            .ok_or_else(|| OdooError::internal("the duplicate query did not return payment ids"))?;
        let duplicate_ids = row.get(1).and_then(Value::as_slice).map(<[Value]>::to_vec).unwrap_or_default();
        let duplicates = recs.model("account.payment").browse(super::ids_of_value(&Value::from_vec(duplicate_ids)));
        result.push((payment_id, duplicates));
    }
    Ok(result)
}
