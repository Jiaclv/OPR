//! The create/write machinery of `account.move.line` ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` lines 2081-2339): the
//! default values, the vals sanitization, the create-values preparation, the
//! `_sync_invoice` context manager, and the `create`/`write` overrides.
//!
//! The `create`/`write` overrides wrap their body in the context managers
//! `account.move._check_balanced` and `account.move._sync_dynamic_lines`
//! (units account-mdl-account_move_3/4), entered through their in-crate
//! closure-taking forms around the `_sync_invoice` phases.

use std::future::Future;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields::{FieldDef, field_key};
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;

use super::helpers::{
    currency_round, ids_of_value, ids_value, is_invoice, ret_records, ret_value,
};

// ---------------------------------------------------------------------------
// Shared helpers.
// ---------------------------------------------------------------------------

/// The `vals_list` argument of a `@api.model_create_multi` method: a list of
/// dicts (a single dict for backward compatibility, as in Python).
fn vals_list_of(value: &Value) -> OdooResult<Vec<Object>> {
    match value {
        Value::Object(_) => Ok(vec![Object::from_value(value)?]),
        Value::Null => Ok(Vec::new()),
        _ => {
            let items = Vec::<Value>::from_value(value)?;
            let mut vals_list = Vec::with_capacity(items.len());
            for item in &items {
                vals_list.push(Object::from_value(item)?);
            }
            Ok(vals_list)
        }
    }
}

/// The inlined body of `account.move._get_protected_vals(vals, records)`
/// (account_move.py:4008): the fields of ``vals`` that must not be invalidated
/// or recomputed while ``records`` is written.
///
/// Deviation: the Python helper returns `(fields, record)` pairs, whose
/// recordsets cannot travel through a dynamic call (contract §13), so the
/// registry logic is inlined here instead of calling
/// `account.move._get_protected_vals` (see the status file).
async fn protected_vals(
    recs: &Records,
    vals: &Object,
    records: &Records,
) -> OdooResult<Vec<(Vec<FieldDef>, Records)>> {
    let registry = recs.env().registry();
    let class = registry.get_model(records.model_name())?;
    let field_computed = registry.field_computed()?;
    let mut protected: Vec<FieldDef> = Vec::new();
    for fname in vals.keys() {
        if fname == "tax_totals" {
            continue; // Skip protecting tax_totals since it is updated explicitly after create/write
        }
        let Ok(field) = class.get_field(fname) else {
            continue;
        };
        let is_writable_compute = field.compute.is_some() && field.readonly != Some(true);
        if field.inverse.is_some() || is_writable_compute {
            let key = field_key(&field.model_name, &field.name);
            // Python: `protected.update(self.pool.field_computed.get(field, [field]))`
            let computed = field_computed.get(&key).cloned().unwrap_or_else(|| vec![key.clone()]);
            for computed_key in computed {
                let Ok(computed_class) = registry.get_model(&computed_key.0) else { continue };
                let Ok(computed_field) = computed_class.get_field(&computed_key.1) else { continue };
                if !protected
                    .iter()
                    .any(|f| f.model_name == computed_field.model_name && f.name == computed_field.name)
                {
                    protected.push(computed_field.clone());
                }
            }
        }
    }
    if protected.is_empty() {
        return Ok(Vec::new());
    }
    // Python: `[(protected, rec) for rec in records]`
    Ok(vec![(protected, records.clone())])
}

/// The body of `_sanitize_vals(self, vals)` (account_move_line.py:2096),
/// shared by the registered method and the create/write call sites.
async fn sanitize_vals_impl(recs: &Records, vals: Object) -> OdooResult<Object> {
    let mut vals = vals;
    // if 'debit' in vals or 'credit' in vals:
    if vals.contains_key("debit") || vals.contains_key("credit") {
        // vals = vals.copy() — the port works on its own clone
        // This is used for negative amounts in debit/credit for manual inputs
        // (to stay in same debit/credit as input)
        let move_id = vals.get("move_id").cloned().unwrap_or(Value::Bool(false));
        if move_id.is_truthy() {
            let company_storno = recs
                .model("account.move")
                .browse(ids_of_value(&move_id))
                .recs("company_id")
                .await?
                .get("account_storno")
                .await?
                .is_truthy();
            if company_storno {
                let is_storno = vals.get("is_storno").cloned().unwrap_or(Value::Bool(false));
                let debit = vals.get("debit").cloned().unwrap_or(v!(0));
                let credit = vals.get("credit").cloned().unwrap_or(v!(0));
                // vals['is_storno'] = vals.get('is_storno', False)
                //     or (vals.get('debit', 0) < 0 or vals.get('credit', 0) < 0)
                let negative = debit.to_f64().unwrap_or(0.0) < 0.0 || credit.to_f64().unwrap_or(0.0) < 0.0;
                vals.insert(
                    "is_storno".to_string(),
                    Value::from(is_storno.is_truthy() || negative),
                );
            }
        }
        // debit = vals.pop('debit', 0)
        let debit = vals.shift_remove("debit").unwrap_or(v!(0)).to_f64().unwrap_or(0.0);
        // credit = vals.pop('credit', 0)
        let credit = vals.shift_remove("credit").unwrap_or(v!(0)).to_f64().unwrap_or(0.0);
        // if 'balance' not in vals:
        //     vals['balance'] = debit - credit
        if !vals.contains_key("balance") {
            vals.insert("balance".to_string(), Value::from(debit - credit));
        }
    }
    // if (vals.get('matching_number') and not vals['matching_number'].startswith('I')
    //         and not self.env.context.get('skip_matching_number_check')):
    let matching_number = vals.get("matching_number").cloned().unwrap_or(Value::Bool(false));
    let skip_matching_number_check = recs
        .env()
        .context()
        .get("skip_matching_number_check")
        .is_some_and(Value::is_truthy);
    if matching_number.is_truthy()
        && !matching_number.to_string().starts_with('I')
        && !skip_matching_number_check
    {
        // vals['matching_number'] = f"I{vals['matching_number']}"
        vals.insert(
            "matching_number".to_string(),
            Value::from(format!("I{}", matching_number.to_string())),
        );
    }
    Ok(vals)
}

// ---------------------------------------------------------------------------
// `_sync_invoice` (account_move_line.py:2137) — a `@contextmanager`; the port
// splits it into the enter (`sync_invoice_before`) and exit
// (`sync_invoice_after`) phases around the guarded body, so that the other
// context managers nest exactly like the Python `with` statement.
// ---------------------------------------------------------------------------

/// `existing()` (account_move_line.py:2142): the sync-relevant amounts of the
/// container records, keyed by record id.
async fn sync_invoice_existing(_recs: &Records, container_records: &Records) -> OdooResult<Vec<(Id, Object)>> {
    // container['records'].with_context(skip_invoice_line_sync=True)
    //     .filtered(lambda l: l.move_id.is_invoice(True))
    let records = container_records.with_context(vals! {"skip_invoice_line_sync": true});
    let filtered = records
        .filtered(|l| {
            Box::pin(async move { Ok(is_invoice(&l.recs("move_id").await?, true).await?) })
        })
        .await?;
    let mut existing = Vec::with_capacity(filtered.len());
    for line in filtered.iter() {
        let currency = line.recs("currency_id").await?;
        let company_currency = line.recs("company_id").await?.recs("currency_id").await?;
        // {
        //     'amount_currency': line.currency_id.round(line.amount_currency),
        //     'balance': line.company_id.currency_id.round(line.balance),
        //     'currency_rate': line.currency_rate,
        //     'price_subtotal': line.currency_id.round(line.price_subtotal),
        //     'move_type': line.move_id.move_type,
        // }
        let amount_currency = line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
        let balance = line.get("balance").await?.to_f64().unwrap_or(0.0);
        let price_subtotal = line.get("price_subtotal").await?.to_f64().unwrap_or(0.0);
        let mut values = Object::new();
        values.insert(
            "amount_currency".to_string(),
            Value::from(currency_round(&currency, amount_currency).await?),
        );
        values.insert(
            "balance".to_string(),
            Value::from(currency_round(&company_currency, balance).await?),
        );
        values.insert("currency_rate".to_string(), line.get("currency_rate").await?);
        values.insert(
            "price_subtotal".to_string(),
            Value::from(currency_round(&currency, price_subtotal).await?),
        );
        values.insert("move_type".to_string(), line.recs("move_id").await?.get("move_type").await?);
        existing.push((line.id()?, values));
    }
    Ok(existing)
}

/// The enter phase of `_sync_invoice`: `None` when the sync is skipped
/// (the `skip_invoice_line_sync` context key; the Python generator yields
/// without the before/after diff).
async fn sync_invoice_before(
    recs: &Records,
    container_records: &Records,
) -> OdooResult<Option<Vec<(Id, Object)>>> {
    // if container['records'].env.context.get('skip_invoice_line_sync'):
    //     yield
    //     return  # avoid infinite recursion
    if container_records
        .env()
        .context()
        .get("skip_invoice_line_sync")
        .is_some_and(Value::is_truthy)
    {
        return Ok(None);
    }
    // before = existing()
    Ok(Some(sync_invoice_existing(recs, container_records).await?))
}

/// The exit phase of `_sync_invoice`: the `amount_currency`/`balance` sync and
/// the re-queue of the `debit`/`credit` computes on
/// `container['records']`.
async fn sync_invoice_after<R>(
    recs: &Records,
    before: Option<Vec<(Id, Object)>>,
    container_records: &Records,
    result: R,
) -> OdooResult<R> {
    let Some(before) = before else {
        return Ok(result);
    };
    // after = existing()
    let after = sync_invoice_existing(recs, container_records).await?;

    // def changed(fname):
    //     return line not in before or before[line][fname] != after[line][fname]
    let changed = |line_id: &Id, fname: &str| -> bool {
        let Some(after_values) = after.iter().find(|(id, _)| id == line_id).map(|(_, values)| values) else {
            return false;
        };
        match before.iter().find(|(id, _)| id == line_id) {
            // `line not in before`
            None => true,
            Some((_, before_values)) => {
                let before_value = before_values.get(fname).cloned().unwrap_or(Value::Bool(false));
                let after_value = after_values.get(fname).cloned().unwrap_or(Value::Bool(false));
                !before_value.py_eq(&after_value)
            }
        }
    };
    // for line in after:
    for (line_id, _values) in &after {
        let line = recs.browse(vec![line_id.clone()]);
        let amount_currency_key = field_key("account.move.line", "amount_currency");
        let balance_key = field_key("account.move.line", "balance");
        let in_before = before.iter().any(|(id, _)| id == line_id);
        // if ((changed('balance') or changed('move_type'))
        //      and not self.env.is_protected(self._fields['amount_currency'], line)
        //      and (not changed('amount_currency') or (line not in before and not line.amount_currency))
        //      and line.currency_id == line.company_id.currency_id):
        //     line.amount_currency = line.balance
        let amount_currency = line.get("amount_currency").await?;
        if (changed(line_id, "balance") || changed(line_id, "move_type"))
            && !recs.env().is_protected(&amount_currency_key, &line)?
            && (!changed(line_id, "amount_currency") || (!in_before && !amount_currency.is_truthy()))
            && line.recs("currency_id").await? == line.recs("company_id").await?.recs("currency_id").await?
        {
            let balance = line.get("balance").await?;
            line.set("amount_currency", balance).await?;
        }
        // if ((changed('amount_currency') or changed('currency_rate') or changed('move_type'))
        //     and not self.env.is_protected(self._fields['balance'], line)
        //     and (not changed('balance') or (line not in before and not line.balance))):
        //     balance = line.company_id.currency_id.round(line.amount_currency / line.currency_rate)
        //     line.balance = balance
        let balance = line.get("balance").await?;
        if (changed(line_id, "amount_currency")
            || changed(line_id, "currency_rate")
            || changed(line_id, "move_type"))
            && !recs.env().is_protected(&balance_key, &line)?
            && (!changed(line_id, "balance") || (!in_before && !balance.is_truthy()))
        {
            let company_currency = line.recs("company_id").await?.recs("currency_id").await?;
            let amount_currency = line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
            let currency_rate = line.get("currency_rate").await?.to_f64().unwrap_or(0.0);
            let balance = currency_round(&company_currency, amount_currency / currency_rate).await?;
            line.set("balance", balance).await?;
        }
    }

    // Since this method is called during the sync, inside of `create`/`write`,
    // these fields already have been computed and marked as so. But this
    // method should re-trigger it since it changes the dependencies.
    // self.env.add_to_compute(self._fields['debit'], container['records'])
    // self.env.add_to_compute(self._fields['credit'], container['records'])
    recs.env().add_to_compute(&field_key("account.move.line", "debit"), container_records)?;
    recs.env().add_to_compute(&field_key("account.move.line", "credit"), container_records)?;
    Ok(result)
}

/// `_sync_invoice(container)` (account_move_line.py:2137): the whole context
/// manager as a closure-taking function — the enter phase, the body, the exit
/// phase reading ``container['records']`` like the Python generator does.
/// The in-crate callers (`account.move._sync_dynamic_lines`, unit
/// account-mdl-account_move_4) use it directly; the registered form is not
/// possible (the body cannot travel through a dynamic call, contract §13).
pub(crate) async fn sync_invoice_impl<T, F>(
    recs: &Records,
    container: &crate::models::account_move_4::SyncContainer,
    body: F,
) -> OdooResult<T>
where
    F: Future<Output = OdooResult<T>>,
{
    // before = existing() — over the container records at enter time
    let before = sync_invoice_before(recs, &crate::models::account_move_4::container_records(container)).await?;
    let result = body.await?;
    // the exit phase reads `container['records']` — what the body left there
    let after_records = crate::models::account_move_4::container_records(container);
    sync_invoice_after(recs, before, &after_records, result).await
}

// ---------------------------------------------------------------------------
// The registered methods.
// ---------------------------------------------------------------------------

method! {
    /// `default_get(self, fields)` (account_move_line.py:2082) — `@api.model`.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // defaults = super().default_get(fields)
        let fields_value =
            Value::from_vec(fields.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>());
        let ret = cx.call_super(recs, &[fields_value], &Object::new()).await?;
        let mut defaults = match ret {
            Ret::Value(value) => Object::from_value(&value)?,
            _ => return Err(OdooError::internal("default_get did not return a dict")),
        };
        // quick_encode_suggestion = self.env.context.get('quick_encoding_vals')
        let quick_encode_suggestion = recs.env().context().get("quick_encoding_vals").cloned();
        let default_display_type = recs.env().context().get("default_display_type").cloned();
        // if quick_encode_suggestion and self.env.context.get('default_display_type')
        //        not in ('line_section', 'line_subsection', 'line_note'):
        let display_type_is_section_or_note = matches!(
            default_display_type.as_ref().map(Value::to_string).as_deref(),
            Some("line_section") | Some("line_subsection") | Some("line_note")
        );
        if let Some(suggestion) = quick_encode_suggestion.filter(|s| s.is_truthy()) {
            if !display_type_is_section_or_note {
                let suggestion = Object::from_value(&suggestion)?;
                // defaults['account_id'] = quick_encode_suggestion['account_id']
                defaults.insert(
                    "account_id".to_string(),
                    suggestion.get("account_id").cloned().ok_or_else(|| {
                        OdooError::internal("KeyError: 'account_id' (quick_encoding_vals)")
                    })?,
                );
                // defaults['price_unit'] = quick_encode_suggestion['price_unit']
                defaults.insert(
                    "price_unit".to_string(),
                    suggestion.get("price_unit").cloned().ok_or_else(|| {
                        OdooError::internal("KeyError: 'price_unit' (quick_encoding_vals)")
                    })?,
                );
                // defaults['tax_ids'] = [Command.set(quick_encode_suggestion['tax_ids'])]
                let tax_ids = suggestion.get("tax_ids").cloned().ok_or_else(|| {
                    OdooError::internal("KeyError: 'tax_ids' (quick_encoding_vals)")
                })?;
                let ids = Vec::<i64>::from_value(&tax_ids)?;
                defaults.insert(
                    "tax_ids".to_string(),
                    Value::from_vec([Value::Int(Command::Set.code()), Value::Bool(false), Value::from_vec(ids)]),
                );
                return Ok(Ret::Value(Value::Object(defaults)));
            }
        }
        // elif ((journal := self.env['account.journal'].browse(
        //            self.env.context.get('journal_id')))
        //       and journal.type not in ('sale', 'purchase')
        //       and journal.default_account_id):
        let journal = recs
            .model("account.journal")
            .browse(ids_of_value(recs.env().context().get("journal_id").unwrap_or(&Value::Bool(false))));
        if !journal.is_empty() {
            let journal_type = journal.get("type").await?.to_string();
            let default_account = journal.recs("default_account_id").await?;
            if journal_type != "sale" && journal_type != "purchase" && !default_account.is_empty() {
                // defaults['account_id'] = journal.default_account_id.id
                defaults.insert(
                    "account_id".to_string(),
                    match default_account.ids().first() {
                        Some(id) => id.to_value(),
                        None => Value::Bool(false),
                    },
                );
            }
        }
        Ok(Ret::Value(Value::Object(defaults)))
    }
}

method! {
    /// `_sanitize_vals(self, vals)` (account_move_line.py:2096).
    pub async fn _sanitize_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let vals = sanitize_vals_impl(recs, vals).await?;
        Ok(Ret::Value(Value::Object(vals)))
    }
}

method! {
    /// `_prepare_create_values(self, vals_list)` (account_move_line.py:2117).
    pub async fn _prepare_create_values(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let init_vals_list = vals_list_of(&vals_list)?;
        // result_vals_list = super()._prepare_create_values(vals_list)
        let ret = cx.call_super(recs, &[vals_list], &Object::new()).await?;
        let result_vals_list = match ret {
            Ret::Value(Value::Array(items)) => items,
            _ => return Err(OdooError::internal("_prepare_create_values did not return a list")),
        };
        // for init_vals, res_vals in zip(vals_list, result_vals_list):
        let mut result_vals_list = result_vals_list;
        for (init_vals, res_vals) in init_vals_list.iter().zip(result_vals_list.iter_mut()) {
            let res_vals = match res_vals {
                Value::Object(res_vals) => res_vals,
                other => {
                    return Err(OdooError::internal(format!(
                        "_prepare_create_values must return dicts, got {}",
                        other.py_repr()
                    )));
                }
            };
            // Allow computing the balance based on the amount_currency if it
            // wasn't specified in the create vals.
            // if ('amount_currency' in init_vals and 'balance' not in init_vals
            //         and 'debit' not in init_vals and 'credit' not in init_vals):
            if init_vals.contains_key("amount_currency")
                && !init_vals.contains_key("balance")
                && !init_vals.contains_key("debit")
                && !init_vals.contains_key("credit")
            {
                res_vals.shift_remove("balance");
                res_vals.shift_remove("debit");
                res_vals.shift_remove("credit");
            }
            // if res_vals['display_type'] in ('line_section', 'line_subsection', 'line_note'):
            //     res_vals.pop('account_id')
            let display_type = res_vals.get("display_type").cloned().ok_or_else(|| {
                OdooError::internal("KeyError: 'display_type' (in _prepare_create_values)")
            })?;
            if display_type == v!("line_section")
                || display_type == v!("line_subsection")
                || display_type == v!("line_note")
            {
                res_vals.shift_remove("account_id");
            }
        }
        Ok(Ret::Value(Value::Array(result_vals_list)))
    }
}

method! {
    /// `create(self, vals_list)` (account_move_line.py:2184) —
    /// `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_list = vals_list_of(&vals_list_value)?;
        // moves = self.env['account.move'].browse({vals['move_id'] for vals in vals_list})
        let mut move_ids: Vec<Id> = Vec::new();
        for vals in &vals_list {
            let move_id = vals.get("move_id").cloned().ok_or_else(|| {
                OdooError::internal("KeyError: 'move_id' (account.move.line.create vals)")
            })?;
            for id in ids_of_value(&move_id) {
                if !move_ids.contains(&id) {
                    move_ids.push(id);
                }
            }
        }
        let moves = recs.model("account.move").browse(move_ids);
        // container = {'records': self} — the `_sync_invoice` container; the
        // body reassigns `container['records'] = lines` and the exit phase
        // reads the lines through it (the sequential `container_records` of
        // the guarded body below).
        // move_container = {'records': moves}
        let move_container: crate::models::account_move_4::SyncContainer =
            Arc::new(std::sync::Mutex::new(moves.clone()));

        // Python:
        //     with moves._check_balanced(move_container),\
        //          ExitStack() as exit_stack,\
        //          self.env.protecting(self.env['account.move']._get_protected_vals({}, moves)), \
        //          moves._sync_dynamic_lines(move_container),\
        //          self._sync_invoice(container):
        //
        // The nesting runs through the in-crate closure-taking forms:
        // `check_balanced_impl` (unit account-mdl-account_move_3) around the
        // `protecting` guard around `sync_dynamic_lines_impl` (unit
        // account-mdl-account_move_4) around the `_sync_invoice` phases.
        let lines = crate::models::account_move_3::checks::check_balanced_impl(
            &moves,
            &move_container,
            recs.env()
                .protecting(protected_vals(recs, &Object::new(), &moves).await?, || {
                    let vals_list = vals_list.clone();
                    let moves = moves.clone();
                    let move_container = move_container.clone();
                    async move {
                        crate::models::account_move_4::sync_stack::sync_dynamic_lines_impl(
                            &moves,
                            &move_container,
                            async {
                                // `self._sync_invoice(container)` enter — before-phase
                                let before = sync_invoice_before(recs, recs).await?;
                                // lines = super().create([self._sanitize_vals(vals) for vals in vals_list])
                                let mut sanitized: Vec<Value> = Vec::with_capacity(vals_list.len());
                                for vals in &vals_list {
                                    sanitized.push(Value::Object(sanitize_vals_impl(recs, vals.clone()).await?));
                                }
                                let ret = cx.call_super(recs, &[Value::from_vec(sanitized)], &Object::new()).await?;
                                let lines = ret_records(ret, "super().create")?;
                                // exit_stack.enter_context(self.env.protecting([protected for vals, line in
                                //     zip(vals_list, lines) for protected in
                                //     self.env['account.move']._get_protected_vals(vals, line)]))
                                // — the guard protects those fields through the exits below.
                                let mut exit_what: Vec<(Vec<FieldDef>, Records)> = Vec::new();
                                for (vals, line) in vals_list.iter().zip(lines.iter()) {
                                    exit_what.extend(protected_vals(recs, vals, &line).await?);
                                }
                                // container['records'] = lines
                                let container_records = lines.clone();
                                // self._sync_invoice(container) exit — the after-phase,
                                // inside the ExitStack guard like the Python `with`.
                                let lines = recs
                                    .env()
                                    .protecting(exit_what, || {
                                        let before = before.clone();
                                        let container_records = container_records.clone();
                                        let lines = lines.clone();
                                        async move {
                                            sync_invoice_after(recs, before, &container_records, lines).await
                                        }
                                    })
                                    .await?;
                                Ok(lines)
                            },
                        )
                        .await
                    }
                }),
        )
        .await?;

        // if self.env.context.get('ignore_tax_lock_date') is not _ignore_tax_lock_date:
        //     lines._check_tax_lock_date()
        let ignore_tax_lock_date = recs.env().context().get("ignore_tax_lock_date").cloned();
        if ignore_tax_lock_date.as_ref() != Some(&super::helpers::IGNORE_TAX_LOCK_DATE()) {
            lines.call("_check_tax_lock_date", &[], &Object::new()).await?;
        }

        // Log changes to move lines on each move
        // if not self._track_disabled():
        let track_disabled = ret_value(
            recs.call("_track_disabled", &[], &Object::new()).await?,
            "_track_disabled",
        )?;
        if !track_disabled.is_truthy() {
            // tracked_fnames = [f for f in self._track_get_fields() if not self._fields[f].related]
            let tracked_fnames = non_related_track_fields(recs).await?;
            // empty_line = self.browse()  # all falsy fields
            let empty_line = recs.browse(());
            for line in lines
                .filtered(|line| {
                    Box::pin(async move {
                        Ok(line.recs("move_id").await?.get("posted_before").await?.is_truthy())
                    })
                })
                .await?
                .iter()
            {
                // initial_values={line.id: {fname: empty_line[fname] for fname in tracked_fnames}}
                let mut initial_values = Object::new();
                let mut line_values = Object::new();
                for fname in &tracked_fnames {
                    // `empty_line[fname]`: the falsy value of the field
                    line_values.insert(fname.clone(), empty_line.get(fname).await?);
                }
                initial_values.insert(line.id()?.to_value().to_string(), Value::Object(line_values));
                // body=_("Journal Item %s created", line._get_html_link(title=f"#{line.id}"))
                let html_link = ret_value(
                    line.call(
                        "_get_html_link",
                        &[],
                        &vals! {"title": Value::from(format!("#{}", line.id()?.to_value().to_string()))},
                    )
                    .await?,
                    "_get_html_link",
                )?
                .to_string();
                let body = format!("Journal Item {} created", html_link);
                let move_recs = line.recs("move_id").await?;
                move_recs.call(
                    "_track_record",
                    &[
                        ids_value(&line),
                        Value::from_vec(tracked_fnames.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>()),
                    ],
                    &vals! {"initial_values": Value::Object(initial_values), "body": body},
                )
                .await?;
            }
        }

        // lines.move_id._synchronize_business_models(['line_ids'])
        lines
            .mapped_recs("move_id")
            .await?
            .call("_synchronize_business_models", &[v!(["line_ids"])], &Object::new())
            .await?;
        // Remove analytic lines created for draft AMLs, after
        // analytic_distribution has been updated
        // lines.filtered(lambda l: l.parent_state == 'draft')
        //     .analytic_line_ids.with_context(skip_analytic_sync=True).unlink()
        let draft_lines = lines
            .filtered(|l| {
                Box::pin(async move { Ok(l.get("parent_state").await? == v!("draft")) })
            })
            .await?;
        draft_lines
            .recs("analytic_line_ids")
            .await?
            .with_context(vals! {"skip_analytic_sync": true})
            .call("unlink", &[], &Object::new())
            .await?;
        // return lines
        Ok(Ret::Records(lines))
    }
}

/// The tracked field names of the model without a `related`
/// (`[f for f in self._track_get_fields() if not self._fields[f].related]`).
async fn non_related_track_fields(recs: &Records) -> OdooResult<Vec<String>> {
    let tracked = ret_value(
        recs.call("_track_get_fields", &[], &Object::new()).await?,
        "_track_get_fields",
    )?;
    let tracked = Vec::<String>::from_value(&tracked)?;
    let mut fnames = Vec::with_capacity(tracked.len());
    for fname in tracked {
        let field = recs.class().get_field(&fname)?;
        if field.related.is_none() {
            fnames.push(fname);
        }
    }
    Ok(fnames)
}

method! {
    /// `write(self, vals)` (account_move_line.py:2217).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // if not vals:
        //     return True
        if vals.is_empty() {
            return Ok(Ret::Value(v!(true)));
        }
        // protected_fields = self._get_lock_date_protected_fields()
        //   (account_move_line.py:3904, unit account-mdl-account_move_line_3)
        let protected_fields_value = ret_value(
            recs.call("_get_lock_date_protected_fields", &[], &Object::new()).await?,
            "_get_lock_date_protected_fields",
        )?;
        let protected_fields = match protected_fields_value {
            Value::Object(fields) => fields,
            _ => return Err(OdooError::internal("_get_lock_date_protected_fields did not return a dict")),
        };
        let protected_list = |key: &str| -> Vec<String> {
            match protected_fields.get(key) {
                Some(Value::Array(items)) => items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect(),
                _ => Vec::new(),
            }
        };
        // account_to_write = self.env['account.account'].browse(vals['account_id'])
        //     if 'account_id' in vals else None
        let account_to_write = match vals.get("account_id") {
            Some(account_id) => Some(recs.model("account.account").browse(ids_of_value(account_id))),
            None => None,
        };

        // Check writing a archived account.
        // if account_to_write and not account_to_write.active:
        if let Some(account) = &account_to_write {
            if !account.is_empty() && !account.get("active").await?.is_truthy() {
                return Err(OdooError::user("You cannot use an archived account."));
            }
        }

        // inalterable_fields = set(self._get_integrity_hash_fields()).union({'inalterable_hash'})
        //   `_get_integrity_hash_fields` (account_move_line.py:3796, unit
        //   account-mdl-account_move_line_3)
        let integrity_fields_value = ret_value(
            recs.call("_get_integrity_hash_fields", &[], &Object::new()).await?,
            "_get_integrity_hash_fields",
        )?;
        let mut inalterable_fields: Vec<String> = Vec::<String>::from_value(&integrity_fields_value)?;
        if !inalterable_fields.contains(&"inalterable_hash".to_string()) {
            inalterable_fields.push("inalterable_hash".to_string());
        }
        // hashed_moves = self.move_id.filtered('inalterable_hash')
        let hashed_moves = recs
            .mapped_recs("move_id")
            .await?
            .filtered_field("inalterable_hash")
            .await?;
        // violated_fields = set(vals) & inalterable_fields
        let violated_fields: Vec<&String> = vals
            .keys()
            .filter(|name| inalterable_fields.contains(*name))
            .collect();
        // if hashed_moves and violated_fields:
        if !hashed_moves.is_empty() && !violated_fields.is_empty() {
            // if hashed_moves.company_id == self.env.company:
            let entries = if hashed_moves.recs("company_id").await? == recs.env().company().await? {
                join_mapped_names(&hashed_moves, "name").await?
            } else {
                // entries = '\n'.join(
                //     f"{company.name}: {', '.join(moves.mapped('name'))}"
                //     for company, moves in hashed_moves.grouped('company_id').items())
                let mut entries = Vec::new();
                for (_key, (_company_value, company_moves)) in hashed_moves.grouped_field("company_id").await? {
                    let company_name = company_moves.recs("company_id").await?.get("name").await?.to_string();
                    entries.push(format!(
                        "{company_name}: {}",
                        comma_mapped_names(&company_moves, "name").await?
                    ));
                }
                entries.join("\n")
            };
            // fields=[f['string'] for f in self.fields_get(violated_fields).values()]
            let fields_value = ret_value(
                recs.call(
                    "fields_get",
                    &[Value::from_vec(
                        violated_fields.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>(),
                    )],
                    &Object::new(),
                )
                .await?,
                "fields_get",
            )?;
            let mut field_strings = Vec::new();
            if let Value::Object(fields) = &fields_value {
                for info in fields.values() {
                    if let Some(string) = info.get("string") {
                        field_strings.push(string.to_string());
                    }
                }
            }
            // raise UserError(_(
            //     "You cannot edit the following fields: %(fields)s.\n"
            //     "The following entries are already hashed:\n%(entries)s", ...))
            return Err(OdooError::user(format!(
                "You cannot edit the following fields: {}.\nThe following entries are already hashed:\n{}",
                Value::from_vec(field_strings.into_iter().map(Value::from)).to_string(),
                entries,
            )));
        }

        // line_to_write = self
        let mut line_to_write = recs.clone();
        // vals = self._sanitize_vals(vals)
        let vals = sanitize_vals_impl(recs, vals).await?;
        // matching2lines = None  # lazy cache
        let mut matching2lines: Option<Value> = None;
        // lines_to_unreconcile = self.env['account.move.line']
        let mut lines_to_unreconcile = recs.model("account.move.line").browse(());
        // st_lines_to_unreconcile = self.env['account.bank.statement.line']
        let mut st_lines_to_unreconcile = recs.model("account.bank.statement.line").browse(());
        // tax_lock_check_ids = []
        let mut tax_lock_check_ids: Vec<Id> = Vec::new();
        for line in recs.iter() {
            let will_change = |field_name: &str| {
                let field_name = field_name.to_string();
                let line = line.clone();
                let vals = vals.clone();
                let recs = recs.clone();
                Box::pin(async move {
                    // self.env['account.move']._field_will_change(line, vals, field_name)
                    //   (account_move.py:7971, unit account-mdl-account_move_7)
                    let ret = recs
                        .model("account.move")
                        .call(
                            "_field_will_change",
                            &[ids_value(&line), Value::Object(vals), Value::from(field_name.as_str())],
                            &Object::new(),
                        )
                        .await?;
                    ret_value(ret, "_field_will_change")
                })
            };
            // if not any(self.env['account.move']._field_will_change(line, vals, field_name)
            //            for field_name in vals):
            let mut any_change = false;
            for field_name in vals.keys() {
                if will_change(field_name).await?.is_truthy() {
                    any_change = true;
                    break;
                }
            }
            if !any_change {
                // line_to_write -= line
                line_to_write = line_to_write.difference(&line)?;
                continue;
            }

            let parent_state = line.get("parent_state").await?;
            // if line.parent_state == 'posted' and any(... for field_name in ('tax_ids', 'tax_line_id')):
            if parent_state == v!("posted") {
                for field_name in ["tax_ids", "tax_line_id"] {
                    if will_change(field_name).await?.is_truthy() {
                        return Err(OdooError::user(
                            "You cannot modify the taxes related to a posted journal item, you should \
                             reset the journal entry to draft to do so.",
                        ));
                    }
                }
            }

            // Check the lock date.
            // if line.parent_state == 'posted' and any(... for field_name in protected_fields['fiscal']):
            if parent_state == v!("posted") {
                for field_name in protected_list("fiscal") {
                    if will_change(&field_name).await?.is_truthy() {
                        // line.move_id._check_fiscal_lock_dates()
                        line.recs("move_id").await?.call("_check_fiscal_lock_dates", &[], &Object::new()).await?;
                        break;
                    }
                }
            }

            // Check the tax lock date.
            // if line.parent_state == 'posted' and any(... for field_name in protected_fields['tax']):
            if parent_state == v!("posted") {
                for field_name in protected_list("tax") {
                    if will_change(&field_name).await?.is_truthy() {
                        // tax_lock_check_ids.append(line.id)
                        tax_lock_check_ids.push(line.id()?);
                        break;
                    }
                }
            }

            // Break the reconciliation.
            let matching_number = line.get("matching_number").await?;
            if matching_number.is_truthy() {
                // changing_fields = {field_name for field_name in protected_fields['reconciliation']
                //                    if self.env['account.move']._field_will_change(line, vals, field_name)}
                let mut changing_fields: Vec<String> = Vec::new();
                for field_name in protected_list("reconciliation") {
                    if will_change(&field_name).await?.is_truthy() {
                        changing_fields.push(field_name);
                    }
                }
                if !changing_fields.is_empty() {
                    // matching2lines = self._reconciled_by_number() if matching2lines is None
                    //     else matching2lines
                    //   (account_move_line.py:3812, unit account-mdl-account_move_line_3;
                    //    the matching number -> recordset map travels as
                    //    matching number -> ids, the RPC convention)
                    if matching2lines.is_none() {
                        matching2lines = Some(ret_value(
                            recs.call("_reconciled_by_number", &[], &Object::new()).await?,
                            "_reconciled_by_number",
                        )?);
                    }
                    let matching_number_string = matching_number.to_string();
                    let reconciled_ids = match &matching2lines {
                        Some(Value::Object(map)) => match map.get(&matching_number_string) {
                            Some(ids) => Vec::<i64>::from_value(ids)?,
                            None => Vec::new(),
                        },
                        _ => Vec::new(),
                    };
                    // if (
                    //     # allow changing the account on all the lines of a
                    //     # reconciliation together
                    //     changing_fields - {'account_id'}
                    //     or not all(reconciled_line in self
                    //                for reconciled_line in matching2lines[line.matching_number])
                    // ):
                    let other_than_account = changing_fields.iter().any(|name| name != "account_id");
                    let all_in_self = reconciled_ids
                        .iter()
                        .all(|id| recs.ids().iter().any(|own| own.as_i64() == Some(*id)));
                    if other_than_account || !all_in_self {
                        lines_to_unreconcile = lines_to_unreconcile.concat_one(&line)?;
                        // st_lines_to_unreconcile += (line.matched_debit_ids.debit_move_id
                        //     + line.matched_credit_ids.credit_move_id).statement_line_id
                        let statement_lines = line
                            .recs("matched_debit_ids")
                            .await?
                            .mapped_recs("debit_move_id")
                            .await?
                            .concat_one(&line.recs("matched_credit_ids").await?.mapped_recs("credit_move_id").await?)?
                            .mapped_recs("statement_line_id")
                            .await?;
                        st_lines_to_unreconcile = st_lines_to_unreconcile.concat_one(&statement_lines)?;
                    }
                }
            }

            // A draft invoice must not stay reconciled with lines of another
            // commercial partner once its partner changes.
            // if (line.matching_number and line.parent_state == 'draft'
            //         and line.move_id.is_invoice(include_receipts=True)
            //         and self.env['account.move']._field_will_change(line, vals, 'partner_id')):
            if matching_number.is_truthy()
                && parent_state == v!("draft")
                && is_invoice(&line.recs("move_id").await?, true).await?
                && will_change("partner_id").await?.is_truthy()
            {
                // new_commercial_partner = self.env['res.partner'].browse(
                //     vals['partner_id']).commercial_partner_id
                let new_commercial_partner = recs
                    .model("res.partner")
                    .browse(ids_of_value(vals.get("partner_id").unwrap_or(&Value::Bool(false))))
                    .recs("commercial_partner_id")
                    .await?;
                // partials = line.matched_debit_ids + line.matched_credit_ids
                // counterparts = (partials.debit_move_id | partials.credit_move_id) - line
                let partials = line
                    .recs("matched_debit_ids")
                    .await?
                    .concat_one(&line.recs("matched_credit_ids").await?)?;
                let counterparts = partials
                    .mapped_recs("debit_move_id")
                    .await?
                    .union_one(&partials.mapped_recs("credit_move_id").await?)?
                    .difference(&line)?;
                // if counterparts.partner_id.commercial_partner_id - new_commercial_partner:
                let other_partners = counterparts
                    .mapped_recs("partner_id")
                    .await?
                    .recs("commercial_partner_id")
                    .await?
                    .difference(&new_commercial_partner)?;
                if !other_partners.is_empty() {
                    lines_to_unreconcile = lines_to_unreconcile.concat_one(&line)?;
                    // st_lines_to_unreconcile += counterparts.statement_line_id
                    let statement_lines = counterparts.mapped_recs("statement_line_id").await?;
                    st_lines_to_unreconcile = st_lines_to_unreconcile.concat_one(&statement_lines)?;
                }
            }
        }

        // lines_to_unreconcile.remove_move_reconcile()
        //   (account_move_line.py:3549, unit account-mdl-account_move_line_3)
        lines_to_unreconcile.call("remove_move_reconcile", &[], &Object::new()).await?;
        // for st_line in st_lines_to_unreconcile:
        //     try:
        //         st_line.move_id._check_fiscal_lock_dates()
        //         st_line.move_id.line_ids._check_tax_lock_date()
        //     except UserError:
        //         st_lines_to_unreconcile -= st_line
        let mut kept_st_lines = st_lines_to_unreconcile.clone();
        for st_line in st_lines_to_unreconcile.iter() {
            let check = async {
                st_line.recs("move_id").await?.call("_check_fiscal_lock_dates", &[], &Object::new()).await?;
                st_line
                    .recs("move_id")
                    .await?
                    .recs("line_ids")
                    .await?
                    .call("_check_tax_lock_date", &[], &Object::new())
                    .await?;
                Ok::<(), OdooError>(())
            };
            if let Err(error) = check.await {
                if !error.is_user_error() {
                    return Err(error);
                }
                kept_st_lines = kept_st_lines.difference(&st_line)?;
            }
        }
        st_lines_to_unreconcile = kept_st_lines;
        // if st_lines_to_unreconcile:
        //     st_lines_to_unreconcile.action_undo_reconciliation()
        if !st_lines_to_unreconcile.is_empty() {
            st_lines_to_unreconcile.call("action_undo_reconciliation", &[], &Object::new()).await?;
        }

        // self.browse(tax_lock_check_ids)._check_tax_lock_date()
        recs.browse(tax_lock_check_ids.clone())
            .call("_check_tax_lock_date", &[], &Object::new())
            .await?;

        // move_container = {'records': self.move_id}
        let moves = recs.recs("move_id").await?;
        let move_container: crate::models::account_move_4::SyncContainer =
            Arc::new(std::sync::Mutex::new(moves.clone()));

        // Python:
        //     with self.move_id._check_balanced(move_container),\
        //          self.env.protecting(self.env['account.move']._get_protected_vals(vals, self)),\
        //          self.move_id._sync_dynamic_lines(move_container),\
        //          self._sync_invoice({'records': self}):
        //
        // The nesting runs through the in-crate closure-taking forms:
        // `check_balanced_impl` (unit account-mdl-account_move_3) around the
        // `protecting` guard around `sync_dynamic_lines_impl` (unit
        // account-mdl-account_move_4) around the `_sync_invoice` phases.
        let result = crate::models::account_move_3::checks::check_balanced_impl(
            &moves,
            &move_container,
            recs.env()
                .protecting(protected_vals(recs, &vals, recs).await?, || {
                    let vals = vals.clone();
                    let tax_lock_check_ids = tax_lock_check_ids.clone();
                    let recs_body = recs.clone();
                    let recs_line_to_write = line_to_write.clone();
                    let moves = moves.clone();
                    let move_container = move_container.clone();
                    async move {
                        crate::models::account_move_4::sync_stack::sync_dynamic_lines_impl(
                            &moves,
                            &move_container,
                            async {
                                // `self._sync_invoice({'records': self})` enter —
                                // before-phase over the original `self`
                                let before = sync_invoice_before(recs, recs).await?;
                                // self = line_to_write
                                // if not self:
                                //     return True
                                let recs = recs_line_to_write;
                                let result = if recs.is_empty() {
                                    Ret::Value(v!(true))
                                } else {
                                    write_body(cx, &recs, &vals, &tax_lock_check_ids).await?
                                };
                                // the `_sync_invoice` exit — the after-phase over the
                                // original `self` (the body's writes are visible through it)
                                let result =
                                    sync_invoice_after(&recs_body, before, &recs_body, result).await?;
                                Ok(result)
                            },
                        )
                        .await
                    }
                }),
        )
        .await?;
        // return result
        Ok(result)
    }
}

/// The `with` body of `write` (account_move_line.py:2321-2338), on the
/// `line_to_write` recordset (the Python body rebinds `self`).
async fn write_body(
    cx: &mut MethodCtx,
    recs: &Records,
    vals: &Object,
    tax_lock_check_ids: &[Id],
) -> OdooResult<Ret> {
    // Log changes to move lines on each move
    // if not self._track_disabled():
    let track_disabled =
        ret_value(recs.call("_track_disabled", &[], &Object::new()).await?, "_track_disabled")?;
    if !track_disabled.is_truthy() {
        let tracked_fnames = non_related_track_fields(recs).await?;
        // for line in self.filtered(lambda l: l.move_id.posted_before):  # Only lines with posted once move.
        for line in recs
            .filtered(|line| {
                Box::pin(async move {
                    Ok(line.recs("move_id").await?.get("posted_before").await?.is_truthy())
                })
            })
            .await?
            .iter()
        {
            // body=_("Journal Item %s updated", line._get_html_link(title=f"#{line.id}"))
            let html_link = ret_value(
                line.call(
                    "_get_html_link",
                    &[],
                    &vals! {"title": Value::from(format!("#{}", line.id()?.to_value().to_string()))},
                )
                .await?,
                "_get_html_link",
            )?
            .to_string();
            let body = format!("Journal Item {} updated", html_link);
            let move_recs = line.recs("move_id").await?;
            move_recs.call(
                "_track_record",
                &[
                    ids_value(&line),
                    Value::from_vec(tracked_fnames.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>()),
                ],
                &vals! {"body": body},
            )
            .await?;
        }
    }

    // result = super().write(vals)
    let result = cx.call_super(recs, &[Value::Object(vals.clone())], &Object::new()).await?;

    // self.move_id._synchronize_business_models(['line_ids'])
    recs.mapped_recs("move_id")
        .await?
        .call("_synchronize_business_models", &[v!(["line_ids"])], &Object::new())
        .await?;
    // if any(field in vals for field in ['account_id', 'currency_id']):
    //     self._check_constrains_account_id_journal_id()
    if vals.contains_key("account_id") || vals.contains_key("currency_id") {
        recs.call("_check_constrains_account_id_journal_id", &[], &Object::new()).await?;
    }

    // double check modified lines in case a tax field was changed on a line
    // that didn't previously affect tax
    // self.browse(tax_lock_check_ids)._check_tax_lock_date()
    recs.browse(tax_lock_check_ids.to_vec())
        .call("_check_tax_lock_date", &[], &Object::new())
        .await?;

    // if 'analytic_line_ids' in vals:
    //     self.filtered(lambda l: l.parent_state == 'draft')
    //         .analytic_line_ids.with_context(skip_analytic_sync=True).unlink()
    if vals.contains_key("analytic_line_ids") {
        recs.filtered(|l| {
            Box::pin(async move { Ok(l.get("parent_state").await? == v!("draft")) })
        })
        .await?
        .recs("analytic_line_ids")
        .await?
        .with_context(vals! {"skip_analytic_sync": true})
        .call("unlink", &[], &Object::new())
        .await?;
    }
    Ok(result)
}

/// `'\n'.join(hashed_moves.mapped('name'))`.
async fn join_mapped_names(recs: &Records, field: &str) -> OdooResult<String> {
    let values = recs.mapped(field).await?;
    Ok(values.iter().map(|value| value.to_string()).collect::<Vec<_>>().join("\n"))
}

/// `', '.join(moves.mapped('name'))` for the per-company entries.
async fn comma_mapped_names(recs: &Records, field: &str) -> OdooResult<String> {
    let values = recs.mapped(field).await?;
    Ok(values.iter().map(|value| value.to_string()).collect::<Vec<_>>().join(", "))
}
