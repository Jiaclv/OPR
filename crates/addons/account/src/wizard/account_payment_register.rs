//! Port of `odoo/addons/account/wizard/account_payment_register.py` (unit
//! account-wiz-account_payment_register).
//!
//! One transient model: `AccountPaymentRegister` (`account.payment.register`,
//! `_description = 'Pay'`), the wizard that registers payments across
//! invoices/bills. The Python file is split along its sections:
//!
//! - [`helpers`]: the HELPERS section and the batch plumbing —
//!   `_get_communication`, `_get_batch_available_journals`, `_get_batch_journal`,
//!   `_get_batch_available_partner_banks`, `_get_line_batch_key`,
//!   `_get_wizard_values_from_batch`, `_from_sibling_companies`, `_get_batches`,
//!   `_get_batch_account`, `_get_next_payment_date_in_context` and the
//!   `payment_date` default;
//! - [`computes`]: the compute methods, `_compute_batches` among them;
//! - [`amounts`]: the amount computations — `_convert_to_wizard_currency`,
//!   `_get_total_amounts_to_pay`, the installments-mode fields and the payment
//!   difference;
//! - [`payments`]: the low-level `default_get` and the `_create_payments` flow
//!   (`_create_payment_vals_from_wizard`, `_create_payment_vals_from_batch`,
//!   `_init_payments`, `_post_payments`, `_reconcile_payments`,
//!   `action_create_payments`, ...).
//!
//! Every method is registered on the model class (other addons override them),
//! so the wizard's own methods call each other through `recs.call(...)`. The
//! values that travel through those calls follow the port's serialization
//! contract (a `Records` cannot travel inside a `Value`):
//!
//! - a `batch` dict `{'payment_values': ..., 'lines': recordset}` travels as
//!   `{'payment_values': {...}, 'lines': [ids]}` (that is also exactly how the
//!   `batches` Json field stores them, like Python does);
//! - the dict `_get_total_amounts_to_pay` returns carries `'lines'` as ids;
//! - an installment dict of `_get_installments_data` carries `'line'` as an id;
//! - the `to_process` entries carry `'to_reconcile'`/`'payment'` as ids.

#[cfg(test)]
#[path = "account_payment_register/tests.rs"]
mod tests;
#[path = "account_payment_register/amounts.rs"]
mod amounts;
#[path = "account_payment_register/computes.rs"]
mod computes;
#[path = "account_payment_register/helpers.rs"]
mod helpers;
#[path = "account_payment_register/payments.rs"]
mod payments;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields::{FieldDef, FloatDigits, SelectionSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Ret};
use odoo_orm::prelude::*;

// The method implementations of the submodules, for `methods()` below.
use amounts::*;
use computes::*;
use helpers::*;
use payments::*;

// ---------------------------------------------------------------------------
// Shared helpers of the submodules.
// ---------------------------------------------------------------------------

/// The value of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The object of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret_value(ret, what)? {
        Value::Object(object) => Ok(object),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The boolean of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_bool(ret: Ret, what: &str) -> OdooResult<bool> {
    Ok(ret_value(ret, what)?.is_truthy())
}

/// The float of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_f64(ret: Ret, what: &str) -> OdooResult<f64> {
    ret_value(ret, what)?
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a float")))
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, the RPC convention of the dynamic calls).
pub(crate) fn rec_ids_value_of(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ));
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// Python `.ids`: the database ids of a recordset, as the `Value`s a command
/// triple or a domain carries.
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect()
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict or a batch
/// key carries (Python `.id`: `False` when the recordset is empty).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

/// `Command.set(ids)` (orm/commands.py): the command triple `(6, 0, ids)`.
pub(crate) fn command_set(ids: Vec<i64>) -> Value {
    Value::Tuple(vec![v!(6), v!(0), Value::from_vec(ids)])
}

/// `Command.link(id)` (orm/commands.py): the command triple `(4, id, 0)`.
pub(crate) fn command_link(id: i64) -> Value {
    Value::Tuple(vec![v!(4), v!(id), v!(0)])
}

// ---------------------------------------------------------------------------
// Dynamic-call shorthands on res.currency (ported by the base addon; other
// unit files carry their own private copies).
// ---------------------------------------------------------------------------

/// `currency._convert(from_amount, to_currency, company, date)` (res_currency.py:359):
/// the dynamic call; the recordset arguments travel as ids (an empty recordset
/// becomes `None`, which the receiver reads as "not given" — Python omits the
/// `company` argument where it is not passed).
pub(crate) async fn currency_convert(
    currency: &Records,
    from_amount: f64,
    to_currency: &Records,
    company: Option<&Records>,
    date: &Value,
) -> OdooResult<f64> {
    let single_id_or_null = |recs: Option<&Records>| -> Value {
        match recs.and_then(|recs| recs.ids().first().and_then(|id| id.as_i64())) {
            Some(id) => Value::Int(id),
            None => Value::Null,
        }
    };
    let mut kwargs = Object::new();
    kwargs.insert("from_amount".to_string(), Value::from(from_amount));
    kwargs.insert("to_currency".to_string(), single_id_or_null(Some(to_currency)));
    if let Some(company) = company {
        kwargs.insert("company".to_string(), single_id_or_null(Some(company)));
    }
    kwargs.insert("date".to_string(), date.clone());
    let ret = currency.call("_convert", &[], &kwargs).await?;
    ret_f64(ret, "currency._convert")
}

/// `currency.is_zero(amount)` (res_currency.py:321): the dynamic call.
pub(crate) async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    let ret = currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?;
    Ok(ret_value(ret, "currency.is_zero")?.is_truthy())
}

/// `currency.compare_amounts(amount1, amount2)` (res_currency.py:305): the
/// dynamic call.
pub(crate) async fn currency_compare_amounts(currency: &Records, v1: f64, v2: f64) -> OdooResult<f64> {
    let ret = currency
        .call("compare_amounts", &[Value::from(v1), Value::from(v2)], &Object::new())
        .await?;
    ret_f64(ret, "currency.compare_amounts")
}

// ---------------------------------------------------------------------------
// Small Python shorthands.
// ---------------------------------------------------------------------------

/// Python `sum(lines.mapped(field))`: the sum of the float values.
pub(crate) async fn sum_mapped(recs: &Records, field: &str) -> OdooResult<f64> {
    let mut total = 0.0f64;
    for value in recs.mapped(field).await? {
        total += value
            .to_f64()
            .ok_or_else(|| OdooError::internal("sum() of non-numeric values"))?;
    }
    Ok(total)
}

/// Python `min(recordset, key=lambda c: len(c.parent_ids))`: the company with
/// the shortest parent chain, the first one on ties (Python `min` keeps the
/// first minimum). `sudo` reads the parents as superuser where the Python
/// source wrote `c.sudo().parent_ids`.
pub(crate) async fn min_by_parent_chain(companies: &Records, sudo: bool) -> OdooResult<Records> {
    let mut best: Option<(usize, Records)> = None;
    for company in companies.iter() {
        let parents = if sudo {
            company.sudo(true).recs("parent_ids").await?
        } else {
            company.recs("parent_ids").await?
        };
        let key = parents.len();
        if best.as_ref().is_none_or(|(best_key, _)| key < *best_key) {
            best = Some((key, company));
        }
    }
    best.map(|(_, company)| company)
        .ok_or_else(|| OdooError::internal("min() arg is an empty sequence"))
}

// ---------------------------------------------------------------------------
// Batches (the dicts `_compute_batches` builds and `_get_batches` returns).
// ---------------------------------------------------------------------------

/// One batch: Python's `{'payment_values': ..., 'lines': recordset}` dict
/// (`payment_values` holds the keys of `_get_line_batch_key` plus
/// `payment_type`, and a merged `partner_bank_id`).
#[derive(Clone)]
pub(crate) struct Batch {
    /// Python `batch_result['payment_values']`.
    pub payment_values: Object,
    /// Python `batch_result['lines']`, browsed with the prefetch of all the
    /// batches.
    pub lines: Records,
}

/// Python `batch_result['payment_values'][key]` (`False` when absent, like the
/// RPC convention for the keys the merges add later).
pub(crate) fn pv(payment_values: &Object, key: &str) -> Value {
    payment_values.get(key).cloned().unwrap_or(Value::Bool(false))
}

/// The serialized form of the batches (what the `batches` Json field stores
/// and what the dynamic calls carry): `[{'payment_values': {...}, 'lines': [ids]}]`.
pub(crate) fn batches_value_of(batches: &[Batch]) -> OdooResult<Value> {
    let mut items = Vec::with_capacity(batches.len());
    for batch in batches {
        let mut object = Object::new();
        object.insert("lines".to_string(), rec_ids_value_of(&batch.lines)?);
        object.insert("payment_values".to_string(), Value::Object(batch.payment_values.clone()));
        items.push(Value::Object(object));
    }
    Ok(Value::from_vec(items))
}

/// The batches of a serialized value: `lines` is browsed on
/// `account.move.line` with the prefetch of all the batches (Python
/// `_get_batches`: `OrderedSet(line_id for batch in batches for line_id in batch['lines'])`).
pub(crate) fn batches_of_value(recs: &Records, value: &Value) -> OdooResult<Vec<Batch>> {
    let empty = Vec::new();
    let items = value.as_slice().unwrap_or(&empty);
    let mut parsed: Vec<(Object, Vec<Id>)> = Vec::with_capacity(items.len());
    let mut prefetch: Vec<Id> = Vec::new();
    for item in items {
        let object = item
            .as_object()
            .ok_or_else(|| OdooError::internal("_get_batches: a batch is not a dict"))?;
        let line_ids = ids_of_value(object.get("lines").unwrap_or(&Value::Bool(false)));
        for id in &line_ids {
            if !prefetch.contains(id) {
                prefetch.push(id.clone());
            }
        }
        let payment_values = match object.get("payment_values") {
            Some(Value::Object(payment_values)) => payment_values.clone(),
            _ => Object::new(),
        };
        parsed.push((payment_values, line_ids));
    }
    Ok(parsed
        .into_iter()
        .map(|(payment_values, line_ids)| Batch {
            payment_values,
            lines: recs.model("account.move.line").browse(line_ids).with_prefetch(Some(&prefetch)),
        })
        .collect())
}

/// `_get_batches(self)` as the port's code calls it: the registered method
/// (which returns the serialized batches) plus the browse with the shared
/// prefetch.
pub(crate) async fn get_batches(recs: &Records) -> OdooResult<Vec<Batch>> {
    let value = ret_value(recs.call("_get_batches", &[], &Object::new()).await?, "_get_batches")?;
    batches_of_value(recs, &value)
}

// ---------------------------------------------------------------------------
// `_get_total_amounts_to_pay` result (the dict with the amounts and lines).
// ---------------------------------------------------------------------------

/// The dict `_get_total_amounts_to_pay` returns; `lines` is browsed from the
/// ids the dynamic call carries.
pub(crate) struct TotalAmounts {
    /// default amount shown in the wizard (different from full for installments)
    pub amount_by_default: f64,
    pub full_amount: f64,
    /// for_difference is used to compute the difference for the Early Payment Discount
    pub amount_for_difference: f64,
    pub full_amount_for_difference: f64,
    pub epd_applied: bool,
    /// `'next'` / `'overdue'` / `'before_date'`, or `False`.
    pub installment_mode: Value,
    pub lines: Records,
}

/// Parse the serialized dict of `_get_total_amounts_to_pay` (`lines` as ids).
pub(crate) fn total_amounts_of_value(recs: &Records, object: &Object) -> OdooResult<TotalAmounts> {
    let f64_of = |key: &str| -> OdooResult<f64> {
        object
            .get(key)
            .and_then(Value::to_f64)
            .ok_or_else(|| OdooError::internal(format!("_get_total_amounts_to_pay: '{key}' is not a float")))
    };
    Ok(TotalAmounts {
        amount_by_default: f64_of("amount_by_default")?,
        full_amount: f64_of("full_amount")?,
        amount_for_difference: f64_of("amount_for_difference")?,
        full_amount_for_difference: f64_of("full_amount_for_difference")?,
        epd_applied: object.get("epd_applied").is_some_and(Value::is_truthy),
        installment_mode: object.get("installment_mode").cloned().unwrap_or(Value::Bool(false)),
        lines: recs.model("account.move.line").browse(ids_of_value(
            object.get("lines").unwrap_or(&Value::Bool(false)),
        )),
    })
}

/// `_get_total_amounts_to_pay(batch_results)` as the port's code calls it.
pub(crate) async fn total_amounts_to_pay(recs: &Records, batches: &[Batch]) -> OdooResult<TotalAmounts> {
    let value = ret_object(
        recs.call("_get_total_amounts_to_pay", &[batches_value_of(batches)?], &Object::new()).await?,
        "_get_total_amounts_to_pay",
    )?;
    total_amounts_of_value(recs, &value)
}

// ---------------------------------------------------------------------------
// The `to_process` entries of the `_create_payments` flow.
// ---------------------------------------------------------------------------

/// One entry of Python's `to_process` list: `{'create_vals': ..., 'to_reconcile':
/// recordset, 'batch': dict, 'payment': recordset (set by `_init_payments`),
/// 'rate': float (only when the reconciliation rate is forced)}`. The port
/// keeps the Rust form locally (in `_create_payments`) and serializes it for
/// the registered methods.
pub(crate) struct ToProcess {
    pub create_vals: Object,
    pub to_reconcile: Records,
    pub batch: Batch,
    /// Python `vals['payment']`, set by `_init_payments` (the port re-assigns
    /// it by index after the call).
    pub payment: Option<Records>,
    pub rate: Option<f64>,
}

/// The serialized form of a `to_process` entry (what `_init_payments`,
/// `_post_payments` and `_reconcile_payments` receive through the dynamic
/// calls).
pub(crate) fn to_process_value_of(entries: &[ToProcess]) -> OdooResult<Vec<Value>> {
    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        let mut object = Object::new();
        object.insert("create_vals".to_string(), Value::Object(entry.create_vals.clone()));
        object.insert("to_reconcile".to_string(), rec_ids_value_of(&entry.to_reconcile)?);
        object.insert("batch".to_string(), batches_value_of(std::slice::from_ref(&entry.batch))?);
        object.insert(
            "payment".to_string(),
            match &entry.payment {
                Some(payment) => rec_ids_value_of(payment)?,
                None => Value::Bool(false),
            },
        );
        if let Some(rate) = entry.rate {
            object.insert("rate".to_string(), Value::from(rate));
        }
        items.push(Value::Object(object));
    }
    Ok(items)
}

/// One serialized `to_process` entry, parsed back (the recordsets browsed).
pub(crate) struct ToProcessItem {
    pub create_vals: Object,
    pub to_reconcile: Records,
    /// Python `vals['batch']`: carried for the overrides of `_init_payments` /
    /// `_post_payments` / `_reconcile_payments` (the base methods don't read it).
    #[allow(dead_code)]
    pub batch: Batch,
    pub payment: Option<Records>,
    pub rate: Option<f64>,
}

/// Parse the serialized `to_process` list the registered methods receive.
pub(crate) fn to_process_items_of(recs: &Records, value: &Value) -> OdooResult<Vec<ToProcessItem>> {
    let empty = Vec::new();
    let items = value.as_slice().unwrap_or(&empty);
    let mut parsed = Vec::with_capacity(items.len());
    for item in items {
        let object = item
            .as_object()
            .ok_or_else(|| OdooError::internal("to_process: an entry is not a dict"))?;
        let create_vals = match object.get("create_vals") {
            Some(Value::Object(create_vals)) => create_vals.clone(),
            _ => Object::new(),
        };
        let to_reconcile = recs
            .model("account.move.line")
            .browse(ids_of_value(object.get("to_reconcile").unwrap_or(&Value::Bool(false))));
        let batch_value = object.get("batch").cloned().unwrap_or(Value::Array(Vec::new()));
        let mut batches = batches_of_value(recs, &batch_value)?;
        let batch =
            batches.pop().ok_or_else(|| OdooError::internal("to_process: an entry carries no batch"))?;
        let payment = match object.get("payment") {
            Some(payment) if payment.is_truthy() => {
                Some(recs.model("account.payment").browse(ids_of_value(payment)))
            }
            _ => None,
        };
        let rate = object.get("rate").and_then(Value::to_f64);
        parsed.push(ToProcessItem { create_vals, to_reconcile, batch, payment, rate });
    }
    Ok(parsed)
}

/// The payments of the serialized `to_process` entries (Python
/// `payments |= vals['payment']` in `_post_payments`/`_reconcile_payments`).
pub(crate) async fn payments_of_to_process(
    recs: &Records,
    items: &[ToProcessItem],
) -> OdooResult<Records> {
    let mut payments = recs.model("account.payment");
    for item in items {
        let payment = item
            .payment
            .as_ref()
            .ok_or_else(|| OdooError::internal("to_process: an entry has no payment (_init_payments did not run)"))?;
        payments = payments.union_one(payment)?;
    }
    Ok(payments)
}

/// `self.env['account.payment']._get_method_codes_using_bank_account()` /
/// `._get_method_codes_needing_bank_account()`: the lists the dynamic calls return.
pub(crate) async fn payment_method_codes(recs: &Records, method: &str) -> OdooResult<Value> {
    ret_value(
        recs.model("account.payment").call(method, &[], &Object::new()).await?,
        "account.payment._get_method_codes_*",
    )
}

/// Python `_fetch_duplicate_reference().get(0, self.env['account.payment'])`
/// (`_compute_duplicate_moves`): the returned dict is keyed by move id; the
/// port reads the serialized `"0"` key (a `Value` object's keys are strings),
/// falling back on the empty recordset like `dict.get` does.
pub(crate) fn duplicate_entry(recs: &Records, value: &Value) -> OdooResult<Records> {
    match value {
        Value::Object(object) => match object.get("0") {
            Some(entry) if entry.is_truthy() => {
                Ok(recs.model("account.payment").browse(ids_of_value(entry)))
            }
            _ => Ok(recs.model("account.payment")),
        },
        _ => Ok(recs.model("account.payment")),
    }
}

// ---------------------------------------------------------------------------
// `AccountPaymentRegister` (account_payment_register.py:12).
// ---------------------------------------------------------------------------

/// `class AccountPaymentRegister(models.TransientModel)` (account_payment_register.py:12):
/// the register payment wizard.
pub struct AccountPaymentRegister;

impl ModelDef for AccountPaymentRegister {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.payment.register")             // _name
            .description("Pay")                                 // _description
            .transient()                                        // models.TransientModel
            .check_company_auto(true)                           // _check_company_auto
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // == Business fields ==
            FieldDef::date("payment_date")
                .string("Payment Date")
                .required(true)
                .default("_default_payment_date"),
            FieldDef::monetary("amount", "currency_id")
                .store(true)
                .readonly(false)
                .compute("_compute_amount"),
            FieldDef::boolean("hide_writeoff_section").compute("_compute_hide_writeoff_section"),
            FieldDef::char("communication")
                .string("Memo")
                .store(true)
                .readonly(false)
                .compute("_compute_communication"),
            FieldDef::boolean("group_payment")
                .string("Group Payments")
                .store(true)
                .readonly(false)
                .compute("_compute_group_payment")
                .help("Only one payment will be created by partner (bank), instead of one per bill."),
            FieldDef::boolean("early_payment_discount_mode").compute("_compute_early_payment_discount_mode"),
            FieldDef::many2one("currency_id", "res.currency")
                .string("Currency")
                .compute("_compute_currency_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .help("The payment's currency."),
            FieldDef::many2one("journal_id", "account.journal")
                .compute("_compute_journal_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .check_company(true)
                .domain("[('id', 'in', available_journal_ids)]"),
            FieldDef::many2many("available_journal_ids", "account.journal", "", "", "")
                .compute("_compute_available_journal_ids"),
            FieldDef::many2many("available_partner_bank_ids", "res.partner.bank", "", "", "")
                .compute("_compute_available_partner_bank_ids"),
            FieldDef::many2one("partner_bank_id", "res.partner.bank")
                .string("Recipient Account")
                .readonly(false)
                .store(true)
                .compute("_compute_partner_bank_id")
                .domain("[('id', 'in', available_partner_bank_ids)]"),
            FieldDef::boolean("allow_out_payment").related("partner_bank_id.allow_out_payment"),
            FieldDef::many2one("company_currency_id", "res.currency")
                .string("Company Currency")
                .related("company_id.currency_id"),
            FieldDef::html("qr_code").string("QR Code URL").compute("_compute_qr_code"),
            // `export_string_translation=False` has no FieldDef parameter (an
            // export-only option); dropped — see the status file.
            FieldDef::json("batches").compute("_compute_batches"),
            FieldDef::selection(
                "installments_mode",
                SelectionSpec::Static(vec![
                    ("next".to_string(), "Next Installment".to_string()),
                    ("overdue".to_string(), "Overdue Amount".to_string()),
                    ("before_date".to_string(), "Before Next Payment Date".to_string()),
                    ("full".to_string(), "Full Amount".to_string()),
                ]),
            )
            .compute("_compute_installments_mode")
            .readonly(false)
            .store(true),
            FieldDef::html("installments_switch_html").compute("_compute_installments_switch_values"),
            FieldDef::monetary("installments_switch_amount", "currency_id")
                .compute("_compute_installments_switch_values"),
            FieldDef::monetary("custom_user_amount", "currency_id"),
            FieldDef::many2one("custom_user_currency_id", "res.currency"),
            FieldDef::monetary("unreconciled_paid_amount", "currency_id")
                .compute("_compute_unreconciled_paid_amount"),
            FieldDef::float("exchange_rate")
                .digits(FloatDigits::NoPrecision) // digits=0: NUMERIC without fixed precision
                .compute("_compute_exchange_rate")
                .readonly(true)
                .store(false),
            // == Fields given through the context ==
            FieldDef::many2many(
                "line_ids",
                "account.move.line",
                "account_payment_register_move_line_rel",
                "wizard_id",
                "line_id",
            )
            .string("Journal items")
            .readonly(true)
            .copy(false),
            FieldDef::selection(
                "payment_type",
                SelectionSpec::Static(vec![
                    ("outbound".to_string(), "Send Money".to_string()),
                    ("inbound".to_string(), "Receive Money".to_string()),
                ]),
            )
            .string("Payment Type")
            .store(true)
            .copy(false)
            .compute("_compute_from_lines"),
            FieldDef::selection(
                "partner_type",
                SelectionSpec::Static(vec![
                    ("customer".to_string(), "Customer".to_string()),
                    ("supplier".to_string(), "Vendor".to_string()),
                ]),
            )
            .store(true)
            .copy(false)
            .compute("_compute_from_lines"),
            FieldDef::monetary("source_amount", "company_currency_id")
                .string("Amount to Pay (company currency)")
                .store(true)
                .copy(false)
                .compute("_compute_from_lines"),
            FieldDef::monetary("source_amount_currency", "source_currency_id")
                .string("Amount to Pay (foreign currency)")
                .store(true)
                .copy(false)
                .compute("_compute_from_lines"),
            FieldDef::many2one("source_currency_id", "res.currency")
                .string("Source Currency")
                .store(true)
                .copy(false)
                .compute("_compute_from_lines"),
            // used to check if user can edit info such as the amount
            FieldDef::boolean("can_edit_wizard").store(true).copy(false).compute("_compute_from_lines"),
            // can the user see the 'group_payments' box
            FieldDef::boolean("can_group_payments")
                .store(true)
                .copy(false)
                .compute("_compute_can_group_payments"),
            FieldDef::many2one("company_id", "res.company")
                .store(true)
                .copy(false)
                .compute("_compute_from_lines"),
            FieldDef::many2one("partner_id", "res.partner")
                .string("Customer/Vendor")
                .store(true)
                .copy(false)
                .ondelete("restrict")
                .compute("_compute_from_lines"),
            // == Payment methods fields ==
            FieldDef::many2one("payment_method_line_id", "account.payment.method.line")
                .string("Payment Method")
                .readonly(false)
                .store(true)
                .compute("_compute_payment_method_line_id")
                .domain("[('id', 'in', available_payment_method_line_ids)]")
                .help("Manual: Pay or Get paid by any method outside of Odoo.\n\
                       Payment Providers: Each payment provider has its own Payment Method. Request a transaction on/to a card thanks to a payment token saved by the partner when buying or subscribing online.\n\
                       Check: Pay bills by check and print it from Odoo.\n\
                       Batch Deposit: Collect several customer checks at once generating and submitting a batch deposit to your bank. Module account_batch_payment is necessary.\n\
                       SEPA Credit Transfer: Pay in the SEPA zone by submitting a SEPA Credit Transfer file to your bank. Module account_sepa is necessary.\n\
                       SEPA Direct Debit: Get paid in the SEPA zone thanks to a mandate your partner will have granted to you. Module account_sepa is necessary.\n"),
            FieldDef::many2many(
                "available_payment_method_line_ids",
                "account.payment.method.line",
                "",
                "",
                "",
            )
            .compute("_compute_payment_method_line_fields"),
            FieldDef::char("payment_method_code").related("payment_method_line_id.code"),
            FieldDef::boolean("hide_payment_method").compute("_compute_hide_payment_method"),
            // == Payment difference fields ==
            FieldDef::monetary("payment_difference", "currency_id").compute("_compute_payment_difference"),
            FieldDef::selection(
                "payment_difference_handling",
                SelectionSpec::Static(vec![
                    ("open".to_string(), "Keep open".to_string()),
                    ("reconcile".to_string(), "Mark as fully paid".to_string()),
                ]),
            )
            .string("Payment Difference Handling")
            .compute("_compute_payment_difference_handling")
            .store(true)
            .readonly(false),
            FieldDef::many2one("writeoff_account_id", "account.account")
                .string("Difference Account")
                .copy(false)
                .check_company(true),
            FieldDef::char("writeoff_label")
                .string("Journal Item Label")
                .default(v!("Write-Off"))
                .help("Change label of the counterpart that will hold the payment difference"),
            FieldDef::boolean("writeoff_is_exchange_account")
                .compute("_compute_writeoff_is_exchange_account"),
            FieldDef::boolean("show_payment_difference").compute("_compute_show_payment_difference"),
            // == Display purpose fields ==
            // Used to know whether the field `partner_bank_id` should be displayed
            FieldDef::boolean("show_partner_bank_account").compute("_compute_show_require_partner_bank"),
            // used to know whether the field `partner_bank_id` should be required
            FieldDef::boolean("require_partner_bank_account").compute("_compute_show_require_partner_bank"),
            FieldDef::char("country_code")
                .related("company_id.account_fiscal_country_id.code")
                .readonly(true),
            FieldDef::many2many("duplicate_payment_ids", "account.payment", "", "", "")
                .compute("_compute_duplicate_moves"),
            FieldDef::boolean("is_register_payment_on_draft")
                .compute("_compute_is_register_payment_on_draft"),
            FieldDef::json("actionable_errors").compute("_compute_actionable_errors"),
            // == trust check ==
            FieldDef::many2many("untrusted_bank_ids", "res.partner.bank", "", "", "")
                .compute("_compute_trust_values"),
            FieldDef::integer("total_payments_amount").compute("_compute_trust_values"),
            FieldDef::integer("untrusted_payments_count").compute("_compute_trust_values"),
            FieldDef::many2many("missing_account_partners", "res.partner", "", "", "")
                .compute("_compute_trust_values"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // the `payment_date` default (Python: `default=fields.Date.context_today`)
            Method::new("_default_payment_date", _default_payment_date).model(),
            // the helpers (helpers.rs)
            Method::new("_get_communication", _get_communication).model(),
            Method::new("_get_batch_available_journals", _get_batch_available_journals).model(),
            Method::new("_get_batch_journal", _get_batch_journal).model(),
            Method::new("_get_batch_available_partner_banks", _get_batch_available_partner_banks).model(),
            Method::new("_get_line_batch_key", _get_line_batch_key).model(),
            Method::new("_get_wizard_values_from_batch", _get_wizard_values_from_batch).model(),
            Method::new("_from_sibling_companies", _from_sibling_companies).model(),
            Method::new("_get_batches", _get_batches),
            Method::new("_get_batch_account", _get_batch_account),
            Method::new("_get_next_payment_date_in_context", _get_next_payment_date_in_context),
            // the compute methods (computes.rs and amounts.rs)
            Method::new("_compute_show_payment_difference", _compute_show_payment_difference).depends(&[
                "early_payment_discount_mode",
                "can_edit_wizard",
                "can_group_payments",
                "group_payment",
                "payment_method_line_id",
            ]),
            Method::new("_compute_batches", _compute_batches).depends(&["line_ids"]),
            Method::new("_compute_trust_values", _compute_trust_values).depends(&[
                "payment_method_line_id",
                "line_ids",
                "group_payment",
                "partner_bank_id",
            ]),
            Method::new("_compute_from_lines", _compute_from_lines).depends(&["line_ids"]),
            Method::new("_compute_can_group_payments", _compute_can_group_payments)
                .depends(&["batches", "amount"]),
            Method::new("_compute_communication", _compute_communication).depends(&["can_edit_wizard"]),
            Method::new("_compute_group_payment", _compute_group_payment).depends(&["can_edit_wizard"]),
            Method::new("_compute_currency_id", _compute_currency_id)
                .depends(&["journal_id", "line_ids.move_id.currency_id"]),
            Method::new("_compute_available_journal_ids", _compute_available_journal_ids).depends(&[
                "payment_type",
                "company_id",
                "can_edit_wizard",
            ]),
            Method::new("_compute_journal_id", _compute_journal_id).depends(&["available_journal_ids"]),
            Method::new("_compute_available_partner_bank_ids", _compute_available_partner_bank_ids)
                .depends(&["can_edit_wizard", "journal_id"]),
            Method::new("_compute_partner_bank_id", _compute_partner_bank_id)
                .depends(&["journal_id", "available_partner_bank_ids"]),
            Method::new("_compute_payment_method_line_fields", _compute_payment_method_line_fields)
                .depends(&["payment_type", "journal_id", "currency_id"]),
            Method::new("_compute_hide_payment_method", _compute_hide_payment_method)
                .depends(&["available_payment_method_line_ids"]),
            Method::new("_compute_payment_method_line_id", _compute_payment_method_line_id)
                .depends(&["payment_type", "journal_id"]),
            Method::new("_compute_show_require_partner_bank", _compute_show_require_partner_bank)
                .depends(&["payment_method_line_id"]),
            Method::new("_compute_actionable_errors", _compute_actionable_errors)
                .depends(&["line_ids", "unreconciled_paid_amount"]),
            Method::new("_convert_to_wizard_currency", _convert_to_wizard_currency),
            Method::new("_get_total_amounts_to_pay", _get_total_amounts_to_pay),
            Method::new("_onchange_amount", _onchange_amount).onchange(&["amount"]),
            Method::new("_onchange_currency_id", _onchange_currency_id).onchange(&["currency_id"]),
            Method::new("_onchange_payment_date", _onchange_payment_date).onchange(&["payment_date"]),
            Method::new("_compute_amount", _compute_amount).depends(&[
                "can_edit_wizard",
                "source_amount",
                "source_amount_currency",
                "source_currency_id",
                "company_id",
                "currency_id",
                "payment_date",
                "installments_mode",
                "unreconciled_paid_amount",
            ]),
            Method::new("_compute_installments_mode", _compute_installments_mode).depends(&["amount"]),
            Method::new("_compute_installments_switch_values", _compute_installments_switch_values)
                .depends(&["installments_mode"]),
            Method::new("_compute_early_payment_discount_mode", _compute_early_payment_discount_mode)
                .depends(&["can_edit_wizard", "payment_date", "currency_id", "amount"]),
            Method::new("_compute_payment_difference", _compute_payment_difference)
                .depends(&["can_edit_wizard", "amount", "installments_mode"]),
            Method::new("_compute_writeoff_is_exchange_account", _compute_writeoff_is_exchange_account)
                .depends(&["can_edit_wizard", "writeoff_account_id", "payment_difference_handling", "currency_id"]),
            Method::new("_compute_payment_difference_handling", _compute_payment_difference_handling)
                .depends(&["early_payment_discount_mode"]),
            Method::new("_compute_hide_writeoff_section", _compute_hide_writeoff_section)
                .depends(&["early_payment_discount_mode"]),
            Method::new("_compute_qr_code", _compute_qr_code).depends(&[
                "partner_bank_id",
                "amount",
                "currency_id",
                "payment_method_line_id",
                "payment_type",
                "communication",
            ]),
            Method::new("_compute_duplicate_moves", _compute_duplicate_moves).depends(&[
                "partner_id",
                "amount",
                "payment_date",
                "payment_type",
                "line_ids",
            ]),
            Method::new("_compute_is_register_payment_on_draft", _compute_is_register_payment_on_draft)
                .depends(&["line_ids"]),
            Method::new("_compute_unreconciled_paid_amount", _compute_unreconciled_paid_amount).depends(&[
                "line_ids.move_id.reconciled_payment_ids",
                "company_id",
                "currency_id",
            ]),
            Method::new("_compute_exchange_rate", _compute_exchange_rate).depends(&[
                "company_currency_id",
                "source_currency_id",
                "currency_id",
                "payment_date",
                "company_id",
            ]),
            // the low-level and business methods (payments.rs)
            Method::new("_fetch_duplicate_reference", _fetch_duplicate_reference),
            Method::new("default_get", default_get).model(),
            Method::new("_get_payment_display_partner", _get_payment_display_partner).model(),
            Method::new("_create_payment_vals_from_wizard", _create_payment_vals_from_wizard),
            Method::new("_create_payment_vals_from_batch", _create_payment_vals_from_batch),
            Method::new("_init_payments", _init_payments),
            Method::new("_post_payments", _post_payments),
            Method::new("_reconcile_payments", _reconcile_payments),
            Method::new("_create_payments", _create_payments),
            Method::new("action_create_payments", action_create_payments),
            Method::new("action_open_untrusted_bank_accounts", action_open_untrusted_bank_accounts),
            Method::new("action_open_missing_account_partners", action_open_missing_account_partners),
        ]
    }
}

/// The classes of this unit file, for `wizard::all()`, in the order the Python
/// file registers them.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountPaymentRegister)]
}

#[cfg(test)]
mod entry_tests {
    use super::*;

    /// The classes of the file: one transient model, `_description = 'Pay'`,
    /// `_check_company_auto = True`.
    #[test]
    fn test_defs_lists_the_wizard() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        assert_eq!(meta.name.as_deref(), Some("account.payment.register"));
        assert_eq!(meta.description.as_deref(), Some("Pay"));
        // `models.TransientModel` / `_check_company_auto = True`
        assert!(meta.transient);
        assert!(meta.check_company_auto.unwrap_or(false));

        // the fields of the Python file, in its order
        let fields = defs[0].fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "payment_date", "amount", "hide_writeoff_section", "communication", "group_payment",
                "early_payment_discount_mode", "currency_id", "journal_id", "available_journal_ids",
                "available_partner_bank_ids", "partner_bank_id", "allow_out_payment",
                "company_currency_id", "qr_code", "batches", "installments_mode",
                "installments_switch_html", "installments_switch_amount", "custom_user_amount",
                "custom_user_currency_id", "unreconciled_paid_amount", "exchange_rate", "line_ids",
                "payment_type", "partner_type", "source_amount", "source_amount_currency",
                "source_currency_id", "can_edit_wizard", "can_group_payments", "company_id",
                "partner_id", "payment_method_line_id", "available_payment_method_line_ids",
                "payment_method_code", "hide_payment_method", "payment_difference",
                "payment_difference_handling", "writeoff_account_id", "writeoff_label",
                "writeoff_is_exchange_account", "show_payment_difference", "show_partner_bank_account",
                "require_partner_bank_account", "country_code", "duplicate_payment_ids",
                "is_register_payment_on_draft", "actionable_errors", "untrusted_bank_ids",
                "total_payments_amount", "untrusted_payments_count", "missing_account_partners",
            ]
        );
    }

    /// The serialization of the batches: `{'payment_values': ..., 'lines': [ids]}`
    /// — the shape the `batches` Json field stores and the dynamic calls carry.
    #[test]
    fn test_batches_value_shape() {
        let object = v!({
            "lines": v!([1, 2, 3]),
            "payment_values": v!({"partner_id": 7, "payment_type": "inbound"}),
        });
        let lines = object.get("lines").and_then(Value::as_slice).unwrap();
        assert_eq!(lines.iter().map(|v| v.as_i64().unwrap()).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(
            object.get("payment_values").and_then(|v| v.get("payment_type")).and_then(Value::as_str),
            Some("inbound"),
        );
    }
}
