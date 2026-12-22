//! Port of `odoo/addons/account/wizard/accrued_orders.py` (unit
//! account-wiz-account_resequence): the module-level `ellipsis` helper and
//! `AccountAccruedOrdersWizard` (`account.accrued.orders.wizard`), the
//! transient wizard that creates the accrual entry of purchase/sale orders.
//!
//! The hooks `_get_accrual_main_line_vals` / `_get_accrual_pending_cogs_vals`
//! are overridden by the purchase and sale addons: the wizard's own methods
//! call each other through `recs.call(...)`. The recordset arguments and
//! results travel as ids (a `Records` cannot travel inside a `Value`), and
//! the models of those ids are recovered from the `active_model` of the
//! context — the same information the Python caller carries in the recordset
//! itself (see `lines_model` / `orders_model` below and the status file).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::lang;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_tools::date_utils::{self, DateLike};
use odoo_tools::float_utils;

use super::{command_create, ids_of_value, json_dumps, json_loads, py_or, rec_ids_value, ret_object, ret_value};

// ---------------------------------------------------------------------------
// Module-level helper (accrued_orders.py:10).
// ---------------------------------------------------------------------------

/// `ellipsis(string, size)` (accrued_orders.py:10): the string, cut to
/// ``size`` characters with an ellipsis when it is longer.
///
/// The purchase and sale accrued-orders units import this helper
/// (`from odoo.addons.account.wizard.accrued_orders import ellipsis`);
/// nothing in this unit file calls it.
#[allow(dead_code)]
pub fn ellipsis(string: &str, size: usize) -> String {
    if string.chars().count() > size {
        let kept: String = string.chars().take(size.saturating_sub(3)).collect();
        return format!("{kept}...");
    }
    string.to_string()
}

// ---------------------------------------------------------------------------
// The active-model helpers: the models of the ids the dynamic calls carry.
// ---------------------------------------------------------------------------

/// The `active_model` of the context (the model the wizard was opened for).
fn active_model_of(recs: &Records) -> String {
    recs.env().context().opt_string("active_model").unwrap_or_default().unwrap_or_default()
}

/// The model of the `lines` the wizard works on: the active model when it is
/// an order line, else the `order_line` of the active orders model.
fn lines_model(recs: &Records) -> Records {
    match active_model_of(recs).as_str() {
        "purchase.order.line" | "purchase.order" => recs.model("purchase.order.line"),
        "sale.order.line" | "sale.order" => recs.model("sale.order.line"),
        other => recs.model(other), // Python: `self.env[active_model]`
    }
}

/// The model of the `orders` the wizard works on: the active model when it is
/// an order, else the order model of the active order lines.
fn orders_model(recs: &Records) -> Records {
    match active_model_of(recs).as_str() {
        "purchase.order.line" | "purchase.order" => recs.model("purchase.order"),
        "sale.order.line" | "sale.order" => recs.model("sale.order"),
        other => recs.model(other), // Python: `self.env[active_model]`
    }
}

// ---------------------------------------------------------------------------
// `AccountAccruedOrdersWizard` (accrued_orders.py:16-335).
// ---------------------------------------------------------------------------

/// The `selection` of `accrual_type` (accrued_orders.py:30-39); also read by
/// `_compute_move_vals` through `_description_selection`.
const ACCRUAL_TYPE_SELECTION: &[(&str, &str)] = &[
    ("bill_to_receive", "Bills to receive"),
    ("billed_not_received", "Billed not received"),
    ("invoice_to_be_issued", "Invoices to be issued"),
    ("invoiced_not_delivered", "Invoiced not delivered"),
];

/// `class AccountAccruedOrdersWizard(models.TransientModel)` (accrued_orders.py:16):
/// "Accrued Orders Wizard"
pub struct AccountAccruedOrdersWizard;

impl ModelDef for AccountAccruedOrdersWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.accrued.orders.wizard") // _name
            .description("Accrued Orders Wizard") // _description
            .check_company_auto(true) // _check_company_auto
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::selection(
                "accrual_type",
                SelectionSpec::Static(
                    ACCRUAL_TYPE_SELECTION.iter().map(|(k, l)| (k.to_string(), l.to_string())).collect(),
                ),
            )
            .string("Accrual Type")
            .required(true),
            FieldDef::many2one("company_id", "res.company").default("_get_default_company"),
            FieldDef::many2one("journal_id", "account.journal")
                .compute("_compute_journal_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .domain("[('type', '=', 'general')]")
                .required(true)
                .check_company(true)
                .string("Journal"),
            FieldDef::date("date").default("_get_default_date").required(true),
            FieldDef::date("reversal_date")
                .compute("_compute_reversal_date")
                .required(true)
                .readonly(false)
                .store(true)
                .precompute(true),
            FieldDef::monetary("amount", "currency_id")
                .string("Amount")
                .help("Specify an arbitrary value that will be accrued on a \
        default account for the entire order, regardless of the products on the different lines."),
            FieldDef::many2one("currency_id", "res.currency")
                .related("company_id.currency_id")
                .string("Company Currency")
                .readonly(true)
                .store(true)
                .help("Utility field to express amount currency"),
            FieldDef::many2one("account_id", "account.account")
                .string("Accrual Account")
                .check_company(true)
                .domain("[('account_type', '=', 'liability_current')] if accrual_type in ('bill_to_receive', 'invoiced_not_delivered') else [('account_type', 'in', ('asset_current', 'asset_prepayments'))]"),
            FieldDef::text("preview_data").compute("_compute_preview_data"),
            FieldDef::boolean("display_amount").compute("_compute_display_amount"),
            FieldDef::many2one("duplicate_entry_id", "account.move").compute("_compute_duplicate_entry"),
            FieldDef::monetary("duplicate_price_total", "currency_id").related("duplicate_entry_id.amount_total"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_default_company", _get_default_company).model(),
            Method::new("_get_default_date", _get_default_date).model(),
            Method::new("_compute_display_amount", _compute_display_amount).depends(&["date", "amount", "account_id"]),
            Method::new("_compute_reversal_date", _compute_reversal_date).depends(&["date"]),
            Method::new("_compute_journal_id", _compute_journal_id).depends(&["company_id"]),
            Method::new("_compute_preview_data", _compute_preview_data)
                .depends(&["date", "journal_id", "account_id", "amount", "accrual_type"]),
            Method::new("_compute_duplicate_entry", _compute_duplicate_entry),
            Method::new("_get_aml_vals", _get_aml_vals),
            Method::new("_merge_aml_vals", _merge_aml_vals),
            Method::new("_get_accrual_lines", _get_accrual_lines),
            Method::new("_compute_move_vals", _compute_move_vals),
            Method::new("_get_accrual_message_body", _get_accrual_message_body),
            Method::new("create_entries", create_entries),
            Method::new("open_duplicate", open_duplicate),
            Method::new("_get_accrual_main_line_vals", _get_accrual_main_line_vals),
            Method::new("_get_accrual_pending_cogs_vals", _get_accrual_pending_cogs_vals),
        ]
    }
}

method! {
    /// `_get_default_company(self)` (accrued_orders.py:21): the company of the
    /// first active order.
    pub async fn _get_default_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `if not self.env.context.get('active_model'): return`
        if recs.env().context().get("active_model").is_none_or(|value| !value.is_truthy()) {
            return Ok(Ret::None);
        }
        let active_model = active_model_of(recs);
        let active_ids = recs
            .env()
            .context()
            .get("active_ids")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'active_ids'"))?;
        let orders = recs.model(&active_model).browse(ids_of_value(&active_ids));
        // `return orders and orders[0].company_id.id`
        if orders.is_empty() {
            return Ok(Ret::None);
        }
        let company = orders.at(0)?.recs("company_id").await?;
        Ok(Ret::Value(super::m2o_id_value(&company)))
    }
}

method! {
    /// `_get_default_date(self)` (accrued_orders.py:27): the last day of the
    /// previous month.
    pub async fn _get_default_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `date_utils.get_month(fields.Date.context_today(self))[0] - relativedelta(days=1)`
        let today = date_context_today(recs, None).await?;
        let (month_start, _month_end) = date_utils::get_month(today)?;
        let default_date = month_start
            .sub_relative(date_utils::RelativeDelta::days(1))
            .ok_or_else(|| OdooError::internal("_get_default_date: relativedelta overflow"))?;
        Ok(Ret::Value(Value::from(default_date)))
    }
}

method! {
    /// `_compute_display_amount(self)` (accrued_orders.py:74),
    /// `@api.depends('date', 'amount', 'account_id')`.
    pub async fn _compute_display_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `single_order = len(self.env.context['active_ids']) == 1`
        let active_ids = recs
            .env()
            .context()
            .get("active_ids")
            .ok_or_else(|| OdooError::internal("KeyError: 'active_ids'"))?;
        let single_order = active_ids.as_slice().map_or(0, <[Value]>::len) == 1;
        for record in recs.iter() {
            let preview_data = json_loads(&record.get("preview_data").await?.to_string())?;
            // `preview_data.get('groups_vals', [])[0]` — an IndexError when
            // the preview has no group, like Python
            let group = preview_data
                .get("groups_vals")
                .and_then(Value::as_slice)
                .and_then(|groups| groups.first())
                .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
            let lines = group
                .get("items_vals")
                .and_then(Value::as_slice)
                .map_or(0, <[Value]>::len);
            // `record.display_amount = record.amount or (single_order and not lines)`
            let display = record.get("amount").await?.is_truthy() || (single_order && lines == 0);
            record.set("display_amount", Value::Bool(display)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_reversal_date(self)` (accrued_orders.py:82),
    /// `@api.depends('date')`.
    pub async fn _compute_reversal_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let date = record.get("date").await?;
            let reversal_date = record.get("reversal_date").await?;
            if date.is_truthy() && (!reversal_date.is_truthy() || reversal_date.py_cmp(&date) != Some(std::cmp::Ordering::Greater)) {
                // `record.date + relativedelta(days=1)`
                let date = date
                    .as_date()
                    .ok_or_else(|| OdooError::internal("_compute_reversal_date: date is not a date"))?;
                let next = date
                    .add_relative(date_utils::RelativeDelta::days(1))
                    .ok_or_else(|| OdooError::internal("_compute_reversal_date: relativedelta overflow"))?;
                record.set("reversal_date", Value::from(next)).await?;
            } else {
                record.set("reversal_date", reversal_date).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_journal_id(self)` (accrued_orders.py:90),
    /// `@api.depends('company_id')`.
    pub async fn _compute_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let company = record.recs("company_id").await?;
            // `self.env['account.journal'].search([*_check_company_domain(record.company_id), ('type', '=', 'general')], limit=1)`
            let company_domain = ret_value(
                recs.model("account.journal")
                    .call("_check_company_domain", &[super::m2o_id_value(&company)], &Object::new())
                    .await?,
                "account.journal._check_company_domain",
            )?;
            let mut leaves: Vec<Value> = company_domain.as_slice().unwrap_or(&[]).to_vec();
            leaves.push(v!(["type", "=", "general"]));
            let journal = recs
                .model("account.journal")
                .search(&Value::from_vec(leaves), 0, Some(1), None)
                .await?;
            record.set("journal_id", super::m2o_id_value(&journal)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_preview_data(self)` (accrued_orders.py:98),
    /// `@api.depends('date', 'journal_id', 'account_id', 'amount', 'accrual_type')`.
    pub async fn _compute_preview_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let company = record.recs("company_id").await?;
            let currency = company.recs("currency_id").await?;
            // `self.env['account.move']._move_dict_to_preview_vals(record._compute_move_vals()[0], record.company_id.currency_id)`
            let result = ret_value(record.call("_compute_move_vals", &[], &Object::new()).await?, "_compute_move_vals")?;
            let move_vals = result
                .idx(0)
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| OdooError::internal("_compute_move_vals did not return a triplet"))?;
            let preview_vals = ret_value(
                recs.model("account.move")
                    .call(
                        "_move_dict_to_preview_vals",
                        &[Value::Object(move_vals), super::m2o_id_value(&currency)],
                        &Object::new(),
                    )
                    .await?,
                "account.move._move_dict_to_preview_vals",
            )?;
            let preview_columns = v!([
                v!({"field": "account_id", "label": "Account"}),
                v!({"field": "name", "label": "Label"}),
                v!({"field": "debit", "label": "Debit", "class": "text-end text-nowrap"}),
                v!({"field": "credit", "label": "Credit", "class": "text-end text-nowrap"}),
            ]);
            let preview = v!({
                "groups_vals": preview_vals,
                "options": v!({"columns": preview_columns}),
            });
            record.set("preview_data", json_dumps(&preview)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_duplicate_entry(self)` (accrued_orders.py:117) — the field
    /// is kept for compatibility ("TODO: remove the field in master").
    pub async fn _compute_duplicate_entry(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            record.set("duplicate_entry_id", Value::Bool(false)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_aml_vals(self, is_purchase, order, balance, amount_currency,
    /// account_id, label="", analytic_distribution=None)` (accrued_orders.py:121):
    /// the vals of one accrual move line; `order` travels as the ids of the
    /// `purchase.order`/`sale.order` records (per `is_purchase`).
    pub async fn _get_aml_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let is_purchase = p.get("is_purchase", Value::Bool(false))?.is_truthy();
        let order: Value = p.get("order", Value::Bool(false))?;
        let balance = p.get("balance", Value::from(0.0))?.to_f64().unwrap_or(0.0);
        let amount_currency = p.get("amount_currency", Value::from(0.0))?.to_f64().unwrap_or(0.0);
        let account_id: Value = p.get("account_id", Value::Bool(false))?;
        let label: String = p.get("label", Value::from(""))?.to_string();
        let analytic_distribution: Option<Value> = p.opt("analytic_distribution")?;
        p.done()?;
        // `balance`/`amount_currency` use the expense/income account's sign
        // convention (debit positive); flip for sale, whose entries mirror
        // the purchase ones.
        let (balance, amount_currency) = if is_purchase { (balance, amount_currency) } else { (-balance, -amount_currency) };
        let mut values = vals! {
            "name": label,
            "debit": if balance > 0.0 { balance } else { 0.0 },
            "credit": if balance < 0.0 { -balance } else { 0.0 },
            "account_id": account_id,
        };
        if let Some(distribution) = analytic_distribution.filter(Value::is_truthy) {
            values.insert("analytic_distribution".to_string(), distribution);
        }
        // `len(order) == 1 and self.company_id.currency_id != order.currency_id`
        let order_model = if is_purchase { "purchase.order" } else { "sale.order" };
        let order_ids = ids_of_value(&order);
        let order = recs.model(order_model).browse(order_ids);
        if order.len() == 1 && recs.recs("company_id").await?.recs("currency_id").await? != order.recs("currency_id").await? {
            let order_currency = order.recs("currency_id").await?;
            values.insert("amount_currency".to_string(), Value::from(amount_currency));
            values.insert("currency_id".to_string(), super::m2o_id_value(&order_currency));
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

method! {
    /// `_merge_aml_vals(self, vals_list)` (accrued_orders.py:145): merge
    /// account.move.line vals (as built by `_get_aml_vals`) that share the same
    /// account and currency into one line each, summing their balance and
    /// blending their analytic distributions (weighted by each line's own
    /// balance). A merged line's `amount_currency` is zeroed out, like the
    /// wizard's other consolidated lines: a combined foreign-currency total
    /// across heterogeneous source lines isn't a meaningful figure. Lines
    /// posted to a distinct account, or the only line on their account, are
    /// left untouched.
    pub async fn _merge_aml_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Bool(false))?;
        p.done()?;
        let empty: Vec<Value> = Vec::new();
        let vals_list = vals_list.as_slice().unwrap_or(&empty);
        // `groups.setdefault((vals['account_id'], vals.get('currency_id')), []).append(vals)`
        // — an insertion-ordered map (Python dict order), built as a `Vec` of
        // entries (the unit crate has no `indexmap` dependency).
        let mut groups: Vec<(String, Vec<Object>)> = Vec::new();
        for vals in vals_list {
            let vals = vals
                .as_object()
                .ok_or_else(|| OdooError::internal("_merge_aml_vals: a vals is not a dict"))?;
            let key = format!(
                "{}|{}",
                vals.get("account_id").cloned().unwrap_or(Value::Bool(false)).to_json(),
                vals.get("currency_id").cloned().unwrap_or(Value::Bool(false)).to_json(),
            );
            match groups.iter_mut().find(|(group_key, _)| *group_key == key) {
                Some((_, group)) => group.push(vals.clone()),
                None => groups.push((key, vec![vals.clone()])),
            }
        }

        let mut merged_list: Vec<Value> = Vec::new();
        for (_key, group) in groups {
            if group.len() == 1 {
                merged_list.push(Value::Object(group[0].clone()));
                continue;
            }
            // `balances = [vals['debit'] - vals['credit'] for vals in group]`
            let mut balances = Vec::with_capacity(group.len());
            let mut total_balance = 0.0f64;
            let mut total_weight = 0.0f64;
            for vals in &group {
                let debit = vals.get("debit").and_then(Value::to_f64).unwrap_or(0.0);
                let credit = vals.get("credit").and_then(Value::to_f64).unwrap_or(0.0);
                let balance = debit - credit;
                total_balance += balance;
                total_weight += balance.abs();
                balances.push(balance);
            }
            let mut analytic_distribution: Object = Object::new();
            for (vals, balance) in group.iter().zip(&balances) {
                let weight = if total_weight != 0.0 { balance.abs() / total_weight } else { 0.0 };
                let distribution = vals
                    .get("analytic_distribution")
                    .cloned()
                    .filter(Value::is_truthy)
                    .unwrap_or_else(|| v!({}));
                for (account_id, percentage) in distribution.as_object().unwrap_or(&Object::new()) {
                    let percentage = percentage.to_f64().unwrap_or(0.0);
                    let entry = analytic_distribution.entry(account_id.clone()).or_insert(Value::from(0.0));
                    *entry = Value::from(entry.to_f64().unwrap_or(0.0) + percentage * weight);
                }
            }
            let mut merged_vals = group[0].clone();
            merged_vals.insert("debit".to_string(), Value::from(if total_balance > 0.0 { total_balance } else { 0.0 }));
            merged_vals.insert("credit".to_string(), Value::from(if total_balance < 0.0 { -total_balance } else { 0.0 }));
            if merged_vals.contains_key("amount_currency") {
                merged_vals.insert("amount_currency".to_string(), Value::from(0.0));
            }
            if !analytic_distribution.is_empty() {
                merged_vals.insert("analytic_distribution".to_string(), Value::Object(analytic_distribution));
            } else {
                merged_vals.shift_remove("analytic_distribution");
            }
            merged_list.push(Value::Object(merged_vals));
        }
        Ok(Ret::Value(Value::from_vec(merged_list)))
    }
}

method! {
    /// `_get_accrual_lines(self, order, lines, accrual_entry_date)` (accrued_orders.py:185):
    /// of `lines` (candidates from a single order), the ones that still
    /// need an accrual as of `accrual_entry_date`. The amount check can't be
    /// a domain since it depends on the `accrual_entry_date` context.
    /// `order` and `lines` travel as ids (the lines model is recovered from
    /// the `active_model` of the context, see [`lines_model`]); the result is
    /// returned as ids.
    pub async fn _get_accrual_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let order: Value = p.get("order", Value::Bool(false))?;
        let lines: Value = p.get("lines", Value::Bool(false))?;
        let accrual_entry_date: Value = p.get("accrual_entry_date", Value::Bool(false))?;
        p.done()?;
        let lines_recs = lines_model(recs).browse(ids_of_value(&lines));
        // `(lines & order.order_line)` — the order is browsed on the orders
        // model the lines belong to
        let order_recs = lines_recs.recs("order_id").await?;
        let _ = order_recs; // the order recordset itself is only used through its lines
        let order_lines = lines_model(recs)
            .browse(ids_of_value(&order))
            .recs("order_line")
            .await?;
        let candidate_lines = lines_recs.intersect(&order_lines)?;
        // `lines._get_accrual_domain()` — the purchase/sale order lines own it
        let domain = ret_value(
            lines_recs.call("_get_accrual_domain", &[], &Object::new()).await?,
            "_get_accrual_domain",
        )?;
        let candidate_lines = candidate_lines.filtered_domain(&Domain::new(&domain)?).await?;
        // `candidate_lines.with_context(accrual_entry_date=accrual_entry_date)`
        let dated_lines = candidate_lines.with_context(vals! {"accrual_entry_date": accrual_entry_date});
        // `self.env['decimal.precision'].precision_get('Product Unit')`
        let precision_digits = ret_value(
            recs.model("decimal.precision")
                .call("precision_get", &[v!("Product Unit")], &Object::new())
                .await?,
            "decimal.precision.precision_get",
        )?
        .to_i64()
        .unwrap_or(2);
        // `fields.Float.compare(l.amount_to_invoice_at_date, 0, precision_digits=precision_digits) != 0`
        let lines = dated_lines
            .filtered(|line| {
                Box::pin(async move {
                    let amount = line.get("amount_to_invoice_at_date").await?.to_f64().unwrap_or(0.0);
                    Ok(float_utils::float_compare(amount, 0.0, Some(precision_digits), None)? != 0)
                })
            })
            .await?;
        Ok(Ret::Value(rec_ids_value(&lines)?))
    }
}

method! {
    /// `_compute_move_vals(self)` (accrued_orders.py:197): the vals of the
    /// accrual entry, the orders with entries and the order lines with
    /// entries. The two recordsets of the Python triplet travel as ids (the
    /// orders list stays empty in base account).
    pub async fn _compute_move_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let (move_vals, orders_with_entries, order_lines_with_entries) = compute_move_vals(recs).await?;
        Ok(Ret::Value(v!([
            Value::Object(move_vals),
            orders_with_entries,
            order_lines_with_entries,
        ])))
    }
}

/// `_compute_move_vals(self)` (accrued_orders.py:197), the internal form
/// returning `(move_vals, orders_ids, order_lines_ids)`.
async fn compute_move_vals(recs: &Records) -> OdooResult<(Object, Value, Value)> {
    recs.ensure_one()?;
    let mut move_lines: Vec<Value> = Vec::new();
    let context = recs.env().context();
    let active_ids = context
        .get("active_ids")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'active_ids'"))?;
    let company = recs.recs("company_id").await?;
    let is_purchase = orders_model(recs).model_name() == "purchase.order";
    let lines = if matches!(active_model_of(recs).as_str(), "purchase.order.line" | "sale.order.line") {
        // `lines = self.env[active_model].with_company(self.company_id).browse(self.env.context['active_ids'])`
        lines_model(recs)
            .browse(ids_of_value(&active_ids))
            .with_company(&company)
            .await?
    } else {
        // `orders = self.env[active_model].with_company(...).browse(...); lines = orders.order_line.filtered(lambda x: x.product_id)`
        let orders = orders_model(recs)
            .browse(ids_of_value(&active_ids))
            .with_company(&company)
            .await?;
        orders
            .recs("order_line")
            .await?
            .filtered(|line| Box::pin(async move { Ok(line.get("product_id").await?.is_truthy()) }))
            .await?
    };
    // `if orders.filtered(lambda o: o.company_id != self.company_id):`
    let company_id = super::m2o_id_value(&company);
    let other_company = orders_model(recs)
        .browse(ids_of_value(&active_ids))
        .filtered(|order| {
            let company_id = company_id.clone();
            Box::pin(async move {
                let order_company = order.get("company_id").await?;
                Ok(!order_company.py_eq(&company_id))
            })
        })
        .await?;
    if !other_company.is_empty() {
        return Err(OdooError::user("Entries can only be created for a single company at a time."));
    }
    // `mixed_currencies = len(orders.currency_id) > 1`
    let orders_currency = orders_model(recs)
        .browse(ids_of_value(&active_ids))
        .mapped_recs("currency_id")
        .await?;
    let mixed_currencies = orders_currency.len() > 1;
    if mixed_currencies && !context.get("accrual_allow_mixed_currencies").is_some_and(Value::is_truthy) {
        return Err(OdooError::user("Cannot create an accrual entry with orders in different currencies."));
    }
    let orders_with_entries: Vec<Value> = Vec::new(); // never appended to in base account
    let mut order_lines_with_entries: Vec<Records> = Vec::new();
    let mut total_balance = 0.0f64;
    let amount = recs.get("amount").await?.to_f64().unwrap_or(0.0);
    // `for order, product_lines in lines.grouped('order_id').items():`
    let grouped = lines.grouped_field("order_id").await?;
    for (_key, (order_id, product_lines)) in grouped {
        // The key value is the id of the order (a many2one); the Python key
        // is the order recordset itself.
        let order = orders_model(recs).browse(ids_of_value(&order_id));
        if orders_model(recs).browse(ids_of_value(&active_ids)).len() == 1
            && !product_lines.is_empty()
            && recs.get("amount").await?.is_truthy()
            && !order.recs("order_line").await?.is_empty()
        {
            total_balance = amount;
            let order_line = product_lines.at(0)?;
            let product = order_line.recs("product_id").await?;
            // `product.with_company(order.company_id).product_tmpl_id.get_product_accounts(fiscal_pos=order.fiscal_position_id)`
            let order_company = order.recs("company_id").await?;
            let product_in_company = product.with_company(&order_company).await?;
            let tmpl = product_in_company.recs("product_tmpl_id").await?;
            let fiscal_position = order.recs("fiscal_position_id").await?;
            let accounts = ret_object(
                tmpl.call("get_product_accounts", &[], &vals! {"fiscal_pos": super::m2o_id_value(&fiscal_position)})
                    .await?,
                "get_product_accounts",
            )?;
            // `if is_purchase and product.valuation == 'real_time': account = accounts['stock_valuation']
            //  else: account = accounts['expense' if is_purchase else 'income']`
            let valuation = product.get("valuation").await?;
            let account_key = if is_purchase && valuation.as_str() == Some("real_time") {
                "stock_valuation"
            } else if is_purchase {
                "expense"
            } else {
                "income"
            };
            let account = accounts
                .get(account_key)
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("KeyError: {account_key:?}")))?;
            let distribution = py_or(&order_line.get("analytic_distribution").await?, &v!({}));
            let values = get_aml_vals(
                recs,
                is_purchase,
                &rec_ids_value(&order)?,
                amount,
                0.0,
                super::m2o_value_id(&account),
                "Manual entry",
                Some(distribution),
            )
            .await?;
            move_lines.push(command_create(&values));
        } else {
            // `accrual_entry_date = fields.Date.from_string(accrual_entry_date) if accrual_entry_date else self.date`
            let accrual_entry_date = match context.get("accrual_entry_date") {
                Some(value) if value.is_truthy() => Value::from(value.as_date().ok_or_else(|| {
                    OdooError::internal("fields.Date.from_string: accrual_entry_date is not a date")
                })?),
                _ => recs.get("date").await?,
            };
            // `order_lines = self._get_accrual_lines(order, lines, accrual_entry_date)`
            let order_lines_ids = ret_value(
                recs.call(
                    "_get_accrual_lines",
                    &[rec_ids_value(&order)?, rec_ids_value(&lines)?, accrual_entry_date.clone()],
                    &Object::new(),
                )
                .await?,
                "_get_accrual_lines",
            )?;
            let order_lines = lines.browse(ids_of_value(&order_lines_ids));
            // `order_lines_with_entries |= order_lines`
            order_lines_with_entries.push(order_lines.clone());
            // `main_vals_list, main_counterpart_vals_list = self._get_accrual_main_line_vals(order_lines, accrual_entry_date)`
            let (main_vals_list, main_counterpart_vals_list) =
                accrual_hook_vals(recs, "_get_accrual_main_line_vals", &order_lines, &accrual_entry_date).await?;
            // `cogs_vals_list, cogs_counterpart_vals_list = self._get_accrual_pending_cogs_vals(order_lines, accrual_entry_date)`
            let (cogs_vals_list, cogs_counterpart_vals_list) =
                accrual_hook_vals(recs, "_get_accrual_pending_cogs_vals", &order_lines, &accrual_entry_date).await?;
            for vals in main_vals_list
                .into_iter()
                .chain(cogs_vals_list)
                .chain(main_counterpart_vals_list)
                .chain(cogs_counterpart_vals_list)
            {
                move_lines.push(command_create(&vals));
            }
        }
    }
    // Manual amount case: a single globalized counterpart on the manually chosen account.
    // `if not self.company_id.currency_id.is_zero(total_balance):`
    let company_currency = company.recs("currency_id").await?;
    let is_zero = ret_value(
        company_currency.call("is_zero", &[Value::from(total_balance)], &Object::new()).await?,
        "res.currency.is_zero",
    )?
    .is_truthy();
    if !is_zero {
        let mut analytic_distribution: Object = Object::new();
        // `total = sum(order.amount_total for order in orders)`
        let orders = orders_model(recs).browse(ids_of_value(&active_ids));
        let mut total = 0.0f64;
        for order_value in orders.mapped("amount_total").await? {
            total += order_value.to_f64().unwrap_or(0.0);
        }
        for line in orders.recs("order_line").await?.iter() {
            if line.get("analytic_distribution").await?.is_truthy() {
                let ratio = if total != 0.0 {
                    line.get("price_total").await?.to_f64().unwrap_or(0.0) / total
                } else {
                    0.0
                };
                let distribution = line.get("analytic_distribution").await?;
                for (account_id, share) in distribution.as_object().unwrap_or(&Object::new()) {
                    let entry = analytic_distribution.entry(account_id.clone()).or_insert(Value::from(0.0));
                    *entry = Value::from(entry.to_f64().unwrap_or(0.0) + share.to_f64().unwrap_or(0.0) * ratio);
                }
            }
        }
        let values = get_aml_vals(
            recs,
            is_purchase,
            &rec_ids_value(&orders)?,
            -total_balance,
            0.0,
            super::m2o_value_id(&recs.get("account_id").await?),
            "Accrued total",
            Some(Value::Object(analytic_distribution)),
        )
        .await?;
        move_lines.push(command_create(&values));
    }

    // `if accrual_type_string := dict(self._fields['accrual_type']._description_selection(self.env)).get(self.accrual_type):`
    let accrual_type = recs.get("accrual_type").await?;
    let accrual_type_string = ACCRUAL_TYPE_SELECTION
        .iter()
        .find(|(key, _)| accrual_type.as_str() == Some(key))
        .map(|(_, label)| *label);
    let ref_value = match accrual_type_string {
        Some(accrual_type_string) => {
            let date = lang::format_date(recs, &recs.get("date").await?, None, None).await?;
            // `_("%(accrual_type)s entry as of %(date)s", accrual_type=..., date=...)`
            Value::from(format!("{accrual_type_string} entry as of {date}"))
        }
        None => Value::Null,
    };

    // `currency_id = self.company_id.currency_id.id if mixed_currencies else (orders.currency_id.id or self.company_id.currency_id.id)`
    let currency_id = if mixed_currencies {
        super::m2o_id_value(&company_currency)
    } else {
        py_or(&super::m2o_id_value(&orders_currency), &super::m2o_id_value(&company_currency))
    };
    let move_vals = vals! {
        "ref": ref_value,
        "name": "/",
        "journal_id": super::m2o_value_id(&recs.get("journal_id").await?),
        "date": recs.get("date").await?,
        "line_ids": move_lines,
        "currency_id": currency_id,
    };
    Ok((
        move_vals,
        Value::from_vec(orders_with_entries),
        rec_ids_value(&union_all(&lines, &order_lines_with_entries))?,
    ))
}

/// Python `recordset |= other` chained: the union of the recordsets, in
/// first-occurrence order (``model`` browses the result when ``records`` is
/// empty).
fn union_all(model: &Records, records: &[Records]) -> Records {
    let mut ids: Vec<Id> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for records in records {
        for id in records.ids() {
            if seen.insert(id.clone()) {
                ids.push(id.clone());
            }
        }
    }
    model.browse(ids)
}

/// `self._get_aml_vals(...)` as the internal code calls it: the registered
/// method with `order` carried as ids.
async fn get_aml_vals(
    recs: &Records,
    is_purchase: bool,
    order_ids: &Value,
    balance: f64,
    amount_currency: f64,
    account_id: Value,
    label: &str,
    analytic_distribution: Option<Value>,
) -> OdooResult<Object> {
    let mut kwargs = Object::new();
    if let Some(distribution) = analytic_distribution {
        kwargs.insert("analytic_distribution".to_string(), distribution);
    }
    ret_object(
        recs.call(
            "_get_aml_vals",
            &[
                Value::from(is_purchase),
                order_ids.clone(),
                Value::from(balance),
                Value::from(amount_currency),
                account_id,
                Value::from(label),
            ],
            &kwargs,
        )
        .await?,
        "_get_aml_vals",
    )
}

/// `self._get_accrual_main_line_vals(...)` / `self._get_accrual_pending_cogs_vals(...)`
/// as the internal code calls them: the hook returns
/// `(vals_list, counterpart_vals_list)`; `order_lines` travels as ids.
async fn accrual_hook_vals(
    recs: &Records,
    hook: &str,
    order_lines: &Records,
    accrual_entry_date: &Value,
) -> OdooResult<(Vec<Object>, Vec<Object>)> {
    let ret = ret_value(
        recs.call(hook, &[rec_ids_value(order_lines)?, accrual_entry_date.clone()], &Object::new())
            .await?,
        hook,
    )?;
    let items = ret
        .as_slice()
        .ok_or_else(|| OdooError::internal(format!("{hook} did not return a (vals, counterpart) pair")))?
        .to_vec();
    if items.len() != 2 {
        return Err(OdooError::internal(format!("{hook} did not return a (vals, counterpart) pair")));
    }
    let vals_of = |value: &Value| -> Vec<Object> {
        value
            .as_slice()
            .unwrap_or(&[])
            .iter()
            .filter_map(|item| item.as_object().cloned())
            .collect()
    };
    Ok((vals_of(&items[0]), vals_of(&items[1])))
}

method! {
    /// `_get_accrual_message_body(self, move, reverse_move)` (accrued_orders.py:269);
    /// the moves travel as ids.
    pub async fn _get_accrual_message_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_: Value = p.get("move", Value::Bool(false))?;
        let reverse_move: Value = p.get("reverse_move", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let moves_model = recs.model("account.move");
        let mv = moves_model.browse(ids_of_value(&move_));
        let reverse = moves_model.browse(ids_of_value(&reverse_move));
        // `move._get_html_link()` — the models unit returns the HTML link
        let accrual_entry = ret_value(mv.call("_get_html_link", &[], &Object::new()).await?, "account.move._get_html_link")?
            .to_string();
        let reverse_entry =
            ret_value(reverse.call("_get_html_link", &[], &Object::new()).await?, "account.move._get_html_link")?.to_string();
        let date = recs.get("date").await?.to_string();
        // _('Accrual entry created on %(date)s: %(accrual_entry)s.\
        //     And its reverse entry: %(reverse_entry)s.', ...) — the Python
        // line-continuation keeps the indentation spaces of the second line
        Ok(Ret::Value(Value::from(format!(
            "Accrual entry created on {date}: {accrual_entry}.                And its reverse entry: {reverse_entry}."
        ))))
    }
}

method! {
    /// `create_entries(self, auto_post=True)` (accrued_orders.py:279).
    pub async fn create_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let auto_post = p.get("auto_post", Value::from(true))?.is_truthy();
        p.done()?;
        recs.ensure_one()?;
        if recs.get("reversal_date").await?.py_cmp(&recs.get("date").await?) != Some(std::cmp::Ordering::Greater) {
            return Err(OdooError::user("Reversal date must be posterior to date."));
        }

        // `move_vals, orders_with_entries, order_lines_with_entries = self._compute_move_vals()`
        let result = ret_value(recs.call("_compute_move_vals", &[], &Object::new()).await?, "_compute_move_vals")?;
        let items = result
            .as_slice()
            .ok_or_else(|| OdooError::internal("_compute_move_vals did not return a triplet"))?
            .to_vec();
        if items.len() != 3 {
            return Err(OdooError::internal("_compute_move_vals did not return a triplet"));
        }
        let move_vals = items[0]
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_compute_move_vals: move_vals is not a dict"))?;
        let orders_with_entries = orders_model(recs).browse(ids_of_value(&items[1]));
        let order_lines_with_entries = lines_model(recs).browse(ids_of_value(&items[2]));

        let moves_model = recs.model("account.move");
        let moves = moves_model.create(vec![move_vals]).await?;
        let mv = moves.at(0)?;
        // `order_lines_with_entries.accrual_move_ids = [Command.link(move.id)]`
        let move_id = mv
            .id()?
            .as_i64()
            .ok_or_else(|| OdooError::internal("Command.link on a not-yet-saved move"))?;
        order_lines_with_entries
            .set("accrual_move_ids", v!([super::command_link(move_id)]))
            .await?;
        // `reverse_moves = moves._reverse_moves(default_values_list=[{...} for entry in moves])`
        let reversal_date = recs.get("reversal_date").await?;
        let mut default_values_list = Vec::with_capacity(moves.len());
        for entry_ref in moves.mapped("ref").await? {
            default_values_list.push(v!({
                "ref": format!("Reversal of: {}", entry_ref.to_string()),
                "name": "/",
                "date": reversal_date.clone(),
                // Posted on its own date by the daily auto-post cron, not right away: it must stay
                // draft until then, or its reversing effect (accounting and quantity alike) would
                // apply immediately and cancel the accrual out before it's ever seen.
                "auto_post": "at_date",
            }));
        }
        let reverse_moves = call_recs(
            moves
                .call("_reverse_moves", &[], &vals! {"default_values_list": Value::from_vec(default_values_list)})
                .await?,
            &moves_model,
        );
        let reverse_move = reverse_moves.at(0)?;
        if auto_post {
            moves.call("_post", &[], &Object::new()).await?;
        }
        // `for order in orders_with_entries: order.message_post(body=self._get_accrual_message_body(move, reverse_move))`
        for order in orders_with_entries.iter() {
            let body = ret_value(
                recs.call(
                    "_get_accrual_message_body",
                    &[super::rec_ids_value(&mv)?, super::rec_ids_value(&reverse_move)?],
                    &Object::new(),
                )
                .await?,
                "_get_accrual_message_body",
            )?;
            order.call("message_post", &[], &vals! {"body": body}).await?;
        }
        // `('id', 'in', (moves | reverse_moves).ids)`
        let all_moves = moves.union_one(&reverse_moves)?;
        Ok(Ret::Value(v!({
            "name": "Accrual Moves",
            "type": "ir.actions.act_window",
            "res_model": "account.move",
            "view_mode": "list,form",
            "domain": v!([v!(["id", "in", super::ids_list_value_of(&all_moves)])]),
        })))
    }
}

/// A dynamic-call result known to carry a recordset on `model`.
fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => model.browse(ids_of_value(&value)),
    }
}

method! {
    /// `open_duplicate(self)` (accrued_orders.py:311) — "TODO: remove in master".
    pub async fn open_duplicate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        if recs.get("duplicate_entry_id").await?.is_truthy() {
            let duplicate = recs.recs("duplicate_entry_id").await?;
            return Ok(Ret::Value(v!({
                "type": "ir.actions.act_window",
                "name": "Duplicate Entry",
                "res_model": "account.move",
                "res_id": super::m2o_id_value(&duplicate),
                "view_mode": "form",
                "target": "current",
            })));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_accrual_main_line_vals(self, order_lines, accrual_entry_date)` (accrued_orders.py:323):
    /// hook overridden by purchase/sale; the base implementation raises.
    pub async fn _get_accrual_main_line_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_order_lines, _accrual_entry_date): (Value, Value) =
            (p.get("order_lines", Value::Bool(false))?, p.get("accrual_entry_date", Value::Bool(false))?);
        p.done()?;
        // Python: `raise NotImplementedError`
        Err(OdooError::internal("NotImplementedError: _get_accrual_main_line_vals"))
    }
}

method! {
    /// `_get_accrual_pending_cogs_vals(self, order_lines, accrual_entry_date)` (accrued_orders.py:330):
    /// hook overridden by purchase/sale, for real-time-valued storable
    /// products; the base implementation returns no lines.
    pub async fn _get_accrual_pending_cogs_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_order_lines, _accrual_entry_date): (Value, Value) =
            (p.get("order_lines", Value::Bool(false))?, p.get("accrual_entry_date", Value::Bool(false))?);
        p.done()?;
        Ok(Ret::Value(v!([v!([]), v!([])])))
    }
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountAccruedOrdersWizard)]
}
