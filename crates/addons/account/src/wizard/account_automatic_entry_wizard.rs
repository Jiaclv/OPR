//! Port of `odoo/addons/account/wizard` (unit
//! account-wiz-account_automatic_entry_wizard):
//!
//! - `account_automatic_entry_wizard.py` (553 lines): `AccountAutomaticEntryWizard`
//!   (`account.automatic.entry.wizard`), the wizard that changes the period or
//!   the account of selected journal items — the computes and the
//!   `default_get` in [`automatic_entry`], the move-dict builders and the
//!   `do_action` flow in [`automatic_entry_actions`];
//! - `account_autopost_bills_wizard.py` (22 lines): `AccountAutopostBillsWizard`
//!   (`account.autopost.bills.wizard`, below — three buttons that switch the
//!   autopost mode of a partner);
//! - `account_mail_compose_message_wizard.py` (16 lines): the `mail.compose.message`
//!   extension that attaches the invoice PDF report (below);
//! - `account_merge_wizard.py` (367 lines): `AccountMergeWizard` /
//!   `AccountMergeWizardLine` (`account.merge.wizard`, methods in [`merge_wizard`]);
//! - `account_move_reversal.py` (210 lines): `AccountMoveReversal`
//!   (`account.move.reversal`, methods in [`move_reversal`]);
//! - `account_move_send_batch_wizard.py` (143 lines): `AccountMoveSendBatchWizard`
//!   (`account.move.send.batch.wizard`, methods in [`send_batch`]).
//!
//! The methods inherited from other units (`account.move.send`,
//! `mail.compose.message`, `base.partner.merge.automatic.wizard`, `account.move`,
//! `res.currency`, ...) are called dynamically, as Python does; where a Python
//! parameter is a recordset the dynamic call carries its ids instead (`Records`
//! cannot travel inside a `Value` — see the status file). The Python string
//! formatting of the chatter messages (`str.format`, `Markup % dict`) is
//! expressed by the local helpers [`format_braces`] / [`percent_substitute`].

#[path = "account_automatic_entry_wizard/automatic_entry.rs"]
mod automatic_entry;
#[path = "account_automatic_entry_wizard/automatic_entry_actions.rs"]
mod automatic_entry_actions;
#[path = "account_automatic_entry_wizard/merge_wizard.rs"]
mod merge_wizard;
#[path = "account_automatic_entry_wizard/move_reversal.rs"]
mod move_reversal;
#[path = "account_automatic_entry_wizard/send_batch.rs"]
mod send_batch;
#[cfg(test)]
#[path = "account_automatic_entry_wizard/tests.rs"]
mod tests;
#[cfg(test)]
#[path = "account_automatic_entry_wizard/tests_wizards.rs"]
mod tests_wizards;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

// The method implementations of the submodules, for `methods()` below.
use automatic_entry::*;
use automatic_entry_actions::*;
use merge_wizard::*;
use move_reversal::*;
use send_batch::*;

// ---------------------------------------------------------------------------
// Shared helpers (the conventions of the dynamic calls between units).
// ---------------------------------------------------------------------------

/// The value of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The optional value of a `Ret` (`Ret::None` and falsy values read as `None`,
/// like the Python `if result:` checks around these helpers).
pub(crate) fn ret_opt_value(ret: Ret, what: &str) -> OdooResult<Option<Value>> {
    match ret {
        Ret::Value(value) if value.is_truthy() => Ok(Some(value)),
        Ret::Value(_) | Ret::None => Ok(None),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The object of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret_value(ret, what)? {
        Value::Object(object) => Ok(object),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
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

/// The ids of a dynamic-call argument (an id, a list of ids or a falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<odoo_orm::identifiers::Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(odoo_orm::identifiers::Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(odoo_orm::identifiers::Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// Python `.ids`: the database ids of a recordset (new ids are skipped, like
/// Python's `.ids` of a record under construction).
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect()
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict carries
/// (Python `.id`: `False` when the recordset is empty).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => model.browse(ids_of_value(&value)),
    }
}

/// Python `x or y`: the first truthy value.
pub(crate) fn py_or(a: &Value, b: &Value) -> Value {
    if a.is_truthy() {
        a.clone()
    } else {
        b.clone()
    }
}

/// Python `x and y`: the second value when the first is truthy, the first
/// otherwise.
pub(crate) fn py_and(a: &Value, b: &Value) -> Value {
    if a.is_truthy() {
        b.clone()
    } else {
        a.clone()
    }
}

/// The multi many2one read (`recs.m2o_field` on several records): Python's
/// `convert_to_record_multi` returns the comodel recordset *without
/// duplicates* (fields_relational.py:896); the port's `Records::recs` keeps
/// them, so the sites whose Python checks `len(rec.m2o)` go through here.
pub(crate) fn unique_recs(recs: &Records) -> Records {
    let mut ids: Vec<odoo_orm::identifiers::Id> = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    recs.browse(ids)
}

/// The canonical string of a key value (the stand-in of Python's hashable
/// recordset/tuple keys in a dict): the JSON of the value, objects sorted by
/// key so that equal dicts give equal strings (Python dict equality ignores
/// the insertion order).
pub(crate) fn key_string(value: &Value) -> String {
    match value {
        Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            let mut sorted = Object::new();
            for key in keys {
                sorted.insert(key.clone(), key_string_value(&object[key]));
            }
            serde_json::to_string(&Value::Object(sorted).to_json()).unwrap_or_default()
        }
        other => serde_json::to_string(&other.to_json()).unwrap_or_default(),
    }
}

/// [`key_string`] on the items of an array/tuple (the canonical form of a
/// composite key).
fn key_string_value(value: &Value) -> Value {
    match value {
        Value::Array(_) | Value::Tuple(_) => {
            Value::from_vec(value.as_slice().unwrap_or(&[]).iter().map(key_string_value).collect::<Vec<_>>())
        }
        Value::Object(_) => Value::Str(key_string(value)),
        other => other.clone(),
    }
}

/// `json.dumps(value)` — the compact JSON text (Python's default separators
/// add spaces; the consumers only parse the text back).
pub(crate) fn json_dumps(value: &Value) -> OdooResult<String> {
    serde_json::to_string(&value.to_json())
        .map_err(|err| OdooError::internal(format!("json.dumps failed: {err}")))
}

/// `json.loads(text)` — the `Value` of the JSON text (Python raises
/// `TypeError` on a falsy input; so does the port).
pub(crate) fn json_loads(text: &Value) -> OdooResult<Value> {
    let text = text
        .as_str()
        .ok_or_else(|| OdooError::internal(format!("TypeError: the JSON object must be str, not {}", text.type_name())))?;
    serde_json::from_str::<serde_json::Value>(text)
        .map(Value::from_json)
        .map_err(|err| OdooError::internal(format!("json.loads failed: {err}")))
}

/// Python `string.format(**kwargs)` for the `{name}` placeholders — the exact
/// subset of `str.format` the templates of this file use (named fields; no
/// `{{`/`}}` escape, no positional field, no conversion/format spec).
/// Python raises `KeyError` on a placeholder without a given key.
pub(crate) fn format_braces(template: &str, kwargs: &[(&str, String)]) -> OdooResult<String> {
    let mut result = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        result.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            return Err(OdooError::internal("unclosed '{' in format string"));
        };
        let name = &after[..end];
        let value = kwargs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {name:?}")))?;
        result.push_str(value);
        rest = &after[end + 1..];
    }
    result.push_str(rest);
    Ok(result)
}

/// Python `template % values` (the `%` operator with a mapping): `%(name)s`
/// placeholders, `%%` for a literal percent. Python raises `KeyError` on a
/// placeholder without a given key. Values are substituted as-is; the callers
/// pre-escape them where Python's `Markup % dict` escapes.
pub(crate) fn percent_substitute(template: &str, values: &[(&str, String)]) -> OdooResult<String> {
    let mut result = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(char) = chars.next() {
        if char != '%' {
            result.push(char);
            continue;
        }
        match chars.next() {
            Some('%') => result.push('%'),
            Some('(') => {
                let mut name = String::new();
                let mut closed = false;
                for char in chars.by_ref() {
                    if char == ')' {
                        closed = true;
                        break;
                    }
                    name.push(char);
                }
                if !closed {
                    return Err(OdooError::internal("incomplete format key"));
                }
                if chars.next() != Some('s') {
                    return Err(OdooError::internal(format!("unsupported format character for {name:?}")));
                }
                let value = values
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {name:?}")))?;
                result.push_str(value);
            }
            Some('s') => return Err(OdooError::internal("not enough arguments for format string")),
            other => {
                return Err(OdooError::internal(format!(
                    "unsupported format character {:?}",
                    other.map(|char| char.to_string()).unwrap_or_default()
                )));
            }
        }
    }
    Ok(result)
}

/// Python `template % (value,)` (the `%` operator with a single string): the
/// `%s` placeholders are substituted in order, `%%` for a literal percent.
/// Python raises `TypeError` when the template needs more arguments.
pub(crate) fn percent_substitute_pos(template: &str, values: &[String]) -> OdooResult<String> {
    let mut result = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    let mut position = 0;
    while let Some(char) = chars.next() {
        if char != '%' {
            result.push(char);
            continue;
        }
        match chars.next() {
            Some('%') => result.push('%'),
            Some('s') => {
                let value = values.get(position).ok_or_else(|| {
                    OdooError::internal("TypeError: not enough arguments for format string")
                })?;
                position += 1;
                result.push_str(value);
            }
            other => {
                return Err(OdooError::internal(format!(
                    "unsupported format character {:?}",
                    other.map(|char| char.to_string()).unwrap_or_default()
                )));
            }
        }
    }
    Ok(result)
}

/// `markupsafe.escape(value)` on a plain string: the HTML entities the
/// (already HTML-safe) Markup values carry unchanged.
pub(crate) fn html_escape_str(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&#34;")
        .replace('\'', "&#39;")
}

/// `currency.round(value)` (res_currency.py:247): the dynamic call.
pub(crate) async fn currency_round(currency: &Records, value: f64) -> OdooResult<f64> {
    let ret = currency.call("round", &[Value::from(value)], &Object::new()).await?;
    ret_value(ret, "currency.round")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("currency.round did not return a float"))
}

/// `currency.is_zero(amount)` (res_currency.py:321): the dynamic call.
pub(crate) async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    let ret = currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?;
    Ok(ret_value(ret, "currency.is_zero")?.is_truthy())
}

/// `currency._convert(from_amount, to_currency, company, date)`
/// (res_currency.py:359): the dynamic call (the recordset arguments travel as
/// ids).
pub(crate) async fn currency_convert(
    currency: &Records,
    from_amount: f64,
    to_currency: &Records,
    company: &Records,
    date: &Value,
) -> OdooResult<f64> {
    let mut kwargs = Object::new();
    kwargs.insert("from_amount".to_string(), Value::from(from_amount));
    kwargs.insert("to_currency".to_string(), m2o_id_value(to_currency));
    kwargs.insert("company".to_string(), m2o_id_value(company));
    kwargs.insert("date".to_string(), date.clone());
    let ret = currency.call("_convert", &[], &kwargs).await?;
    ret_value(ret, "currency._convert")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("currency._convert did not return a float"))
}

/// The key the `moves_data` dicts of the sending wizards carry for a move
/// record: Python keys them by recordsets; a `Value` object has string keys,
/// so the port keys them by the record id (the database id, or the display of
/// a new id). The `account.move.send` unit resolves its records against the
/// same keys.
pub(crate) fn move_data_key(recs: &Records) -> OdooResult<String> {
    Ok(match recs.id()? {
        odoo_orm::identifiers::Id::Db(id) => id.to_string(),
        id => id.to_value().to_string(),
    })
}

/// `Command.set(ids)` (orm/commands.py): the command triple `(6, 0, ids)`.
pub(crate) fn command_set(ids: Vec<i64>) -> Value {
    Value::Tuple(vec![v!(6), v!(0), Value::from_vec(ids)])
}

/// `Command.link(id)` (orm/commands.py): the command triple `(4, id, 0)`.
pub(crate) fn command_link(id: i64) -> Value {
    Value::Tuple(vec![v!(4), v!(id), v!(0)])
}

/// `Command.clear()` (orm/commands.py): the command triple `(5, 0, 0)`.
pub(crate) fn command_clear() -> Value {
    Value::Tuple(vec![v!(5), v!(0), v!(0)])
}

/// `Command.create(values)` (orm/commands.py): the command triple `(0, 0, values)`.
pub(crate) fn command_create(values: Object) -> Value {
    Value::Tuple(vec![v!(0), v!(0), Value::Object(values)])
}

// ---------------------------------------------------------------------------
// `AccountAutomaticEntryWizard` (account_automatic_entry_wizard.py:14).
// ---------------------------------------------------------------------------

/// `class AccountAutomaticEntryWizard(models.TransientModel)`
/// (account_automatic_entry_wizard.py:14): "Create Automatic Entries".
pub struct AccountAutomaticEntryWizard;

impl ModelDef for AccountAutomaticEntryWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.automatic.entry.wizard")  // _name
            .description("Create Automatic Entries")       // _description
            .transient()                                   // models.TransientModel
            .check_company_auto(true)                      // _check_company_auto
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // General
            FieldDef::selection(
                "action",
                SelectionSpec::Static(vec![
                    ("change_period".to_string(), "Change Period".to_string()),
                    ("change_account".to_string(), "Change Account".to_string()),
                ]),
            )
            .required(true),
            // JSON value of the moves to be created
            FieldDef::text("move_data").compute("_compute_move_data"),
            // JSON value of the data to be displayed in the previewer
            FieldDef::text("preview_move_data").compute("_compute_preview_move_data"),
            FieldDef::many2many("move_line_ids", "account.move.line", "", "", ""),
            FieldDef::date("date").required(true).default("_default_date"),
            FieldDef::many2one("company_id", "res.company").required(true).readonly(true),
            FieldDef::many2one("company_currency_id", "res.currency").related("company_id.currency_id"),
            FieldDef::float("percentage")
                .string("Percentage")
                .compute("_compute_percentage")
                .readonly(false)
                .store(true)
                .help("Percentage of each line to execute the action on."),
            FieldDef::monetary("total_amount", "company_currency_id")
                .compute("_compute_total_amount")
                .store(true)
                .readonly(false)
                .help("Total amount impacted by the automatic entry."),
            FieldDef::many2one("journal_id", "account.journal")
                .required(true)
                .readonly(false)
                .string("Journal")
                .check_company(true)
                .domain("[('type', '=', 'general')]")
                .compute("_compute_journal_id")
                .inverse("_inverse_journal_id")
                .help("Journal where to create the entry."),
            // change period
            FieldDef::selection(
                "account_type",
                SelectionSpec::Static(vec![
                    ("income".to_string(), "Revenue".to_string()),
                    ("expense".to_string(), "Expense".to_string()),
                ]),
            )
            .compute("_compute_account_type")
            .store(true),
            FieldDef::many2one("expense_accrual_account", "account.account")
                .readonly(false)
                .check_company(true)
                .domain("[('account_type', 'not in', ('asset_receivable', 'liability_payable', 'off_balance'))]")
                .compute("_compute_expense_accrual_account")
                .inverse("_inverse_expense_accrual_account"),
            FieldDef::many2one("revenue_accrual_account", "account.account")
                .readonly(false)
                .check_company(true)
                .domain("[('account_type', 'not in', ('asset_receivable', 'liability_payable', 'off_balance'))]")
                .compute("_compute_revenue_accrual_account")
                .inverse("_inverse_revenue_accrual_account"),
            FieldDef::char("lock_date_message").string("Lock Date Message").compute("_compute_lock_date_message"),
            // change account
            FieldDef::many2one("destination_account_id", "account.account")
                .string("To")
                .help("Account to transfer to.")
                .check_company(true),
            FieldDef::boolean("display_currency_helper")
                .string("Currency Conversion Helper")
                .compute("_compute_display_currency_helper"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // the `date` default (Python: `default=lambda self:
            // fields.Date.context_today(self)`)
            Method::new("_default_date", _default_date).model(),
            Method::new("_compute_expense_accrual_account", _compute_expense_accrual_account).depends(&["company_id"]),
            Method::new("_inverse_expense_accrual_account", _inverse_expense_accrual_account),
            Method::new("_compute_revenue_accrual_account", _compute_revenue_accrual_account).depends(&["company_id"]),
            Method::new("_inverse_revenue_accrual_account", _inverse_revenue_accrual_account),
            Method::new("_compute_journal_id", _compute_journal_id).depends(&["company_id"]),
            Method::new("_inverse_journal_id", _inverse_journal_id),
            Method::new("_constraint_percentage", _constraint_percentage).constrains(&["percentage", "action"]),
            Method::new("_compute_total_amount", _compute_total_amount).depends(&["percentage", "move_line_ids"]),
            Method::new("_compute_percentage", _compute_percentage).depends(&["total_amount", "move_line_ids"]),
            Method::new("_compute_account_type", _compute_account_type).depends(&["move_line_ids"]),
            Method::new("_compute_lock_date_message", _compute_lock_date_message).depends(&["action", "move_line_ids"]),
            Method::new("_compute_display_currency_helper", _compute_display_currency_helper)
                .depends(&["destination_account_id"]),
            Method::new("_check_date", _check_date).constrains(&["date", "move_line_ids"]),
            Method::new("default_get", default_get).model(), // EXTENDS 'base'
            Method::new("_get_cut_off_label_format", _get_cut_off_label_format),
            Method::new("_get_move_dict_vals_change_account", _get_move_dict_vals_change_account),
            Method::new("_get_move_line_dict_vals_change_period", _get_move_line_dict_vals_change_period),
            Method::new("_get_lock_safe_date", _get_lock_safe_date),
            Method::new("_get_move_dict_vals_change_period", _get_move_dict_vals_change_period),
            Method::new("_compute_move_data", _compute_move_data).depends(&[
                "move_line_ids",
                "journal_id",
                "revenue_accrual_account",
                "expense_accrual_account",
                "percentage",
                "date",
                "account_type",
                "action",
                "destination_account_id",
            ]),
            Method::new("_compute_preview_move_data", _compute_preview_move_data).depends(&["move_data"]),
            Method::new("do_action", do_action),
            Method::new("_do_action_change_period", _do_action_change_period),
            Method::new("_do_action_change_account", _do_action_change_account),
            // Transfer utils
            Method::new("_format_new_transfer_move_log", _format_new_transfer_move_log),
            Method::new("_format_transfer_source_log", _format_transfer_source_log),
            Method::new("_format_move_link", _format_move_link),
            Method::new("_format_strings", _format_strings),
        ]
    }
}

// ---------------------------------------------------------------------------
// `AccountAutopostBillsWizard` (account_autopost_bills_wizard.py:4).
// ---------------------------------------------------------------------------

/// `class AccountAutopostBillsWizard(models.TransientModel)`
/// (account_autopost_bills_wizard.py:4): "Autopost Bills Wizard".
pub struct AccountAutopostBillsWizard;

impl ModelDef for AccountAutopostBillsWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.autopost.bills.wizard")  // _name
            .description("Autopost Bills Wizard")         // _description
            .transient()                                  // models.TransientModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("partner_id", "res.partner"),
            FieldDef::char("partner_name").related("partner_id.name"),
            FieldDef::integer("nb_unmodified_bills")
                .string("Number of bills previously unmodified from this partner"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("action_automate_partner", action_automate_partner),
            Method::new("action_ask_later", action_ask_later),
            Method::new("action_never_automate_partner", action_never_automate_partner),
        ]
    }
}

method! {
    /// `action_automate_partner(self)` (account_autopost_bills_wizard.py:12).
    pub async fn action_automate_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            wizard.recs("partner_id").await?.set("autopost_bills", "always").await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_ask_later(self)` (account_autopost_bills_wizard.py:16).
    pub async fn action_ask_later(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            wizard.recs("partner_id").await?.set("autopost_bills", "ask").await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_never_automate_partner(self)` (account_autopost_bills_wizard.py:20).
    pub async fn action_never_automate_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            wizard.recs("partner_id").await?.set("autopost_bills", "never").await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `MailComposeMessage` (account_mail_compose_message_wizard.py:4).
// ---------------------------------------------------------------------------

/// `class MailComposeMessage(models.TransientModel)`
/// (account_mail_compose_message_wizard.py:4): `_name = _inherit =
/// ['mail.compose.message']` — the redefinition case of contract §4.
pub struct MailComposeMessage;

impl ModelDef for MailComposeMessage {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["mail.compose.message".into()],
            ..ModelMeta::new("mail.compose.message").transient()
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_compute_attachment_ids", _compute_attachment_ids)] // EXTENDS
    }
}

method! {
    /// `_compute_attachment_ids(self)` (account_mail_compose_message_wizard.py:8):
    /// attach the invoice PDF report of the moves to the composer.
    pub async fn _compute_attachment_ids(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // EXTENDS
        cx.call_super(recs, args, kwargs).await?;

        for composer in recs.iter() {
            if composer.get("model").await? != v!("account.move") {
                // Python `return` — ends the whole method (the remaining
                // composers are left to their inherited value)
                return Ok(Ret::None);
            }
            // `composer.env[composer.model].browse(composer._evaluate_res_ids())`
            let model = composer.get("model").await?;
            let res_ids = ret_value(
                composer.call("_evaluate_res_ids", &[], &Object::new()).await?,
                "mail.compose.message._evaluate_res_ids",
            )?;
            let move_ = composer
                .env()
                .model(model.as_str().unwrap_or_default())
                .browse(ids_of_value(&res_ids));
            // `composer.attachment_ids += move.invoice_pdf_report_id`
            let report = move_.recs("invoice_pdf_report_id").await?;
            let attachments = composer.recs("attachment_ids").await?;
            let mut ids = ids_list_value_of(&attachments);
            ids.extend(ids_list_value_of(&report));
            composer.set("attachment_ids", Value::from_vec(ids)).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `AccountMergeWizard` (account_merge_wizard.py:8).
// ---------------------------------------------------------------------------

/// `class AccountMergeWizard(models.TransientModel)` (account_merge_wizard.py:8):
/// "Account merge wizard".
pub struct AccountMergeWizard;

impl ModelDef for AccountMergeWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.merge.wizard")  // _name
            .description("Account merge wizard") // _description
            .transient()                         // models.TransientModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2many("account_ids", "account.account", "", "", ""),
            FieldDef::boolean("is_group_by_name")
                .string("Group by name?")
                .default(v!(false))
                .help("Tick this checkbox if you want accounts to be grouped by name for merging."),
            FieldDef::one2many("wizard_line_ids", "account.merge.wizard.line", "wizard_id")
                .compute("_compute_wizard_line_ids")
                .store(true)
                .readonly(false),
            FieldDef::boolean("disable_merge_button").compute("_compute_disable_merge_button"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("default_get", merge_default_get).model(), // EXTENDS 'base'
            Method::new("_get_grouping_key", _get_grouping_key),
            Method::new("_compute_wizard_line_ids", _compute_wizard_line_ids)
                .depends(&["is_group_by_name", "account_ids"]),
            Method::new("_compute_disable_merge_button", _compute_disable_merge_button)
                .depends(&["wizard_line_ids.is_selected", "wizard_line_ids.info"]),
            Method::new("_get_window_action", _get_window_action),
            Method::new("action_merge", action_merge),
            Method::new("_check_access_rights", _check_access_rights).model(),
            Method::new("_action_merge", _action_merge).model(),
        ]
    }
}

// ---------------------------------------------------------------------------
// `AccountMergeWizardLine` (account_merge_wizard.py:229).
// ---------------------------------------------------------------------------

/// `class AccountMergeWizardLine(models.TransientModel)` (account_merge_wizard.py:229):
/// "Account merge wizard line".
pub struct AccountMergeWizardLine;

impl ModelDef for AccountMergeWizardLine {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.merge.wizard.line")   // _name
            .description("Account merge wizard line")  // _description
            .transient()                               // models.TransientModel
            .order("sequence, id")                     // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("wizard_id", "account.merge.wizard").required(true).ondelete("cascade"),
            FieldDef::char("grouping_key"),
            FieldDef::integer("sequence"),
            FieldDef::selection(
                "display_type",
                SelectionSpec::Static(vec![
                    ("line_section".to_string(), "Section".to_string()),
                    ("line_subsection".to_string(), "Subsection".to_string()),
                    ("account".to_string(), "Account".to_string()),
                ]),
            )
            .required(true),
            FieldDef::boolean("is_selected"),
            FieldDef::many2one("account_id", "account.account")
                .string("Account")
                .ondelete("cascade")
                .readonly(true),
            FieldDef::many2many("company_ids", "res.company", "", "", "")
                .string("Companies")
                .related("account_id.company_ids"),
            FieldDef::char("info")
                .string("Info")
                .compute("_compute_info")
                .help("Contains either the section name or error message, depending on the line type."),
            FieldDef::boolean("account_has_hashed_entries").compute("_compute_account_has_hashed_entries"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_account_has_hashed_entries", _compute_account_has_hashed_entries)
                .depends(&["account_id"]),
            Method::new("_compute_info", _compute_info).depends(&[
                "account_id",
                "wizard_id.wizard_line_ids.is_selected",
                "display_type",
            ]),
            Method::new("_get_group_name", _get_group_name),
            Method::new("_apply_different_companies_constraint", _apply_different_companies_constraint),
            Method::new("_apply_hashed_moves_constraint", _apply_hashed_moves_constraint),
        ]
    }
}

// ---------------------------------------------------------------------------
// `AccountMoveReversal` (account_move_reversal.py:7).
// ---------------------------------------------------------------------------

/// `class AccountMoveReversal(models.TransientModel)` (account_move_reversal.py:7):
/// "Account move reversal wizard, it cancel an account move by reversing it."
pub struct AccountMoveReversal;

impl ModelDef for AccountMoveReversal {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.move.reversal")     // _name
            .description("Journal Entry Reversal")   // _description
            .transient()                             // models.TransientModel
            .check_company_auto(true)                // _check_company_auto
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2many("move_ids", "account.move", "account_move_reversal_move", "reversal_id", "move_id")
                .domain("[('state', '=', 'posted')]"),
            FieldDef::many2many(
                "new_move_ids",
                "account.move",
                "account_move_reversal_new_move",
                "reversal_id",
                "new_move_id",
            ),
            FieldDef::date("date")
                .string("Reversal date")
                .default("_default_reversal_date"), // `default=fields.Date.context_today`
            FieldDef::char("reason").string("Reason displayed on Credit Note"),
            FieldDef::many2one("journal_id", "account.journal")
                .string("Journal")
                .required(true)
                .compute("_compute_journal_id")
                .readonly(false)
                .store(true)
                .check_company(true),
            FieldDef::many2one("company_id", "res.company").required(true).readonly(true),
            FieldDef::many2many("available_journal_ids", "account.journal", "", "", "")
                .compute("_compute_available_journal_ids"),
            FieldDef::char("country_code").related("company_id.country_id.code"),
            // computed fields
            FieldDef::monetary("residual", "currency_id").compute("_compute_from_moves"),
            FieldDef::many2one("currency_id", "res.currency").compute("_compute_from_moves"),
            FieldDef::char("move_type").compute("_compute_from_moves"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // the `date` default (Python: `default=fields.Date.context_today`)
            Method::new("_default_reversal_date", _default_reversal_date).model(),
            Method::new("_compute_journal_id", reversal_compute_journal_id).depends(&["move_ids"]),
            Method::new("_compute_available_journal_ids", _compute_available_journal_ids).depends(&["move_ids"]),
            Method::new("_check_journal_type", _check_journal_type).constrains(&["journal_id", "move_ids"]),
            Method::new("default_get", reversal_default_get).model(), // EXTENDS 'base'
            Method::new("_compute_from_moves", _compute_from_moves).depends(&["move_ids"]),
            Method::new("_prepare_default_reversal", _prepare_default_reversal),
            Method::new("reverse_moves", reverse_moves),
            Method::new("refund_moves", refund_moves),
            Method::new("modify_moves", modify_moves),
            Method::new("_modify_default_reverse_values", _modify_default_reverse_values),
        ]
    }
}

// ---------------------------------------------------------------------------
// `AccountMoveSendBatchWizard` (account_move_send_batch_wizard.py:6).
// ---------------------------------------------------------------------------

/// `class AccountMoveSendBatchWizard(models.TransientModel)`
/// (account_move_send_batch_wizard.py:6): "Wizard that handles the sending of
/// multiple invoices."
pub struct AccountMoveSendBatchWizard;

impl ModelDef for AccountMoveSendBatchWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["account.move.send".into()],
            ..ModelMeta::new("account.move.send.batch.wizard")
                .description("Send Invoice Batch Wizard") // _description
                .transient()                              // models.TransientModel
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2many("move_ids", "account.move", "", "", "").required(true),
            FieldDef::json("summary_data").compute("_compute_summary_data"),
            FieldDef::json("alerts").compute("_compute_alerts"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("default_get", send_batch_default_get).model(), // EXTENDS 'base'
            Method::new("_compute_summary_data", _compute_summary_data).depends(&["move_ids"]),
            Method::new("_compute_alerts", _compute_alerts).depends(&["summary_data"]),
            Method::new("_check_move_ids_constraints", _check_move_ids_constraints).constrains(&["move_ids"]),
            Method::new("action_send_and_print", batch_action_send_and_print),
        ]
    }
}

// ---------------------------------------------------------------------------
// The classes of this unit, for `wizard::all()`, in the order the Python files
// register them.
// ---------------------------------------------------------------------------

pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(AccountAutomaticEntryWizard),
        Arc::new(AccountAutopostBillsWizard),
        Arc::new(MailComposeMessage),
        Arc::new(AccountMergeWizard),
        Arc::new(AccountMergeWizardLine),
        Arc::new(AccountMoveReversal),
        Arc::new(AccountMoveSendBatchWizard),
    ]
}
