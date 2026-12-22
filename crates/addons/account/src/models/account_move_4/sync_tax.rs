//! Port of `odoo/addons/account/models/account_move.py` lines 3389-3691 (unit
//! account-mdl-account_move_4): the tax lines and non-deductible base lines
//! context managers of the dynamic lines synchronization.

use std::future::Future;

use odoo::prelude::*;

use odoo_tools::float_utils::float_compare;

use odoo_orm::fields::field_key;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Params;
use odoo_orm::records::Records;

use super::{container_records, m2o_id_of, rec_ids_value_of, ret_value, SyncContainer};

/// A dict keyed by recordsets (the Python `moves_values_before` and friends)
/// becomes `Id`-keyed pairs in the port; this is `dict.get(key)` — `None`
/// when the id has no entry.
fn entry_of<'a, V>(values: &'a [(Id, V)], id: &Id) -> Option<&'a V> {
    values.iter().find(|(entry_id, _)| entry_id == id).map(|(_, value)| value)
}

/// `get_value(record, field)` (account_move.py:3399):
/// `record._fields[field].convert_to_write(record[field], record)`.
async fn get_value(record: &Records, field: &str) -> OdooResult<Value> {
    let field_def = record.class().get_field(field)?;
    let value = record.get(field).await?;
    field_def.convert_to_write(&value, record).await
}

/// `field_has_changed(values, record, field)` (account_move.py:3415):
/// `get_value(record, field) != values.get(record, {}).get(field)`.
async fn field_has_changed(before: &[(Id, Object)], record: &Records, field: &str) -> OdooResult<bool> {
    let current = get_value(record, field).await?;
    let previous = entry_of(before, &record.id()?)
        .and_then(|entry| entry.get(field))
        .cloned()
        .unwrap_or(Value::Null);
    Ok(!current.py_eq(&previous))
}

/// `get_changed_lines(values, records, fields=None)` (account_move.py:3418):
/// the records missing from ``values`` or whose tracked values changed.
async fn get_changed_lines(before: &[(Id, Object)], records: &Records) -> OdooResult<Vec<Records>> {
    let mut changed = Vec::new();
    for record in records.iter() {
        let record_id = record.id()?;
        let is_changed = match entry_of(before, &record_id) {
            None => true,
            Some(entry) => {
                let mut any_changed = false;
                for field in entry.keys() {
                    let field = field.clone();
                    if field_has_changed(before, &record, &field).await? {
                        any_changed = true;
                        break;
                    }
                }
                any_changed
            }
        };
        if is_changed {
            changed.push(record);
        }
    }
    Ok(changed)
}

/// `any_field_has_changed(values, records, fields=None)` (account_move.py:3426).
async fn any_field_has_changed(before: &[(Id, Object)], records: &Records) -> OdooResult<bool> {
    Ok(!get_changed_lines(before, records).await?.is_empty())
}

/// `_sync_tax_lines`' `is_write_needed(line, values)` (account_move.py:3429).
async fn is_write_needed(line: &Records, values: &Object) -> OdooResult<bool> {
    let line_model = line.env().model("account.move.line");
    for (fname, value) in values {
        let field = line_model.class().get_field(fname)?;
        let line_value = line.get(fname).await?;
        let converted = field.convert_to_write(&line_value, line).await?;
        if !converted.py_eq(value) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `grouped_update[key].add(line.id)` with the key
/// `(currency_id, frozendict(to_update))`: the entry holding an equal key
/// gets the line id, else a new entry is appended (a Python `defaultdict(set)`,
/// iteration order kept by the port).
fn add_grouped_update(grouped_update: &mut Vec<(Value, Object, Vec<Id>)>, currency_id: Value, to_update: Object, line_id: Id) {
    let existing = grouped_update.iter_mut().find(|(key_currency, key_values, _lines)| {
        key_currency.py_eq(&currency_id)
            && key_values.len() == to_update.len()
            && key_values
                .iter()
                .all(|(fname, value)| to_update.get(fname).map(|other| other.py_eq(value)).unwrap_or(false))
    });
    if let Some((_key_currency, _key_values, lines)) = existing {
        lines.push(line_id);
    } else {
        grouped_update.push((currency_id, to_update, vec![line_id]));
    }
}

/// `get_base_lines(move)` (account_move.py:3393): the product, epd, rounding
/// and non-deductible product lines.
pub(crate) async fn get_base_lines(move_recs: &Records) -> OdooResult<Records> {
    move_recs
        .recs("line_ids")
        .await?
        .filtered(|line| {
            Box::pin(async move {
                let display_type = line.get("display_type").await?.to_string();
                Ok(matches!(
                    display_type.as_str(),
                    "product" | "epd" | "rounding" | "non_deductible_product"
                ))
            })
        })
        .await
}

/// `get_tax_lines(move)` (account_move.py:3396): the tax lines.
pub(crate) async fn get_tax_lines(move_recs: &Records) -> OdooResult<Records> {
    move_recs.recs("line_ids").await?.filtered_field("tax_repartition_line_id").await
}

/// `get_tax_line_tracked_fields(line)` (account_move.py:3402).
async fn tax_line_tracked_fields(line: &Records) -> OdooResult<Vec<&'static str>> {
    let is_invoice = ret_value(
        line.recs("move_id").await?.call("is_invoice", &[Value::Bool(true)], &Object::new()).await?,
        "is_invoice",
    )?;
    if is_invoice.is_truthy() {
        Ok(vec!["amount_currency", "analytic_distribution"])
    } else {
        Ok(vec!["amount_currency", "balance", "analytic_distribution"])
    }
}

/// `get_base_line_tracked_fields(line)` (account_move.py:3407). The
/// `grouping_key_fields` are the keys of the grouping key of the fake base
/// line (Python calls
/// `AccountTax._prepare_base_line_grouping_key(fake_base_line)` for every
/// line; the result only depends on the fake base line, so the port computes
/// it once).
async fn base_line_tracked_fields(line: &Records, grouping_key_fields: &[String]) -> OdooResult<Vec<String>> {
    let is_invoice = ret_value(
        line.recs("move_id").await?.call("is_invoice", &[Value::Bool(true)], &Object::new()).await?,
        "is_invoice",
    )?;
    let mut fields = grouping_key_fields.to_vec();
    if is_invoice.is_truthy() {
        fields.extend(
            ["price_unit", "quantity", "discount", "deductible_percentage", "extra_tax_data"]
                .into_iter()
                .map(String::from),
        );
    } else {
        fields.push("amount_currency".to_string());
    }
    Ok(fields)
}

/// `_sync_tax_lines(container)` (account_move.py:3389): the context manager
/// recomputing the tax lines (and the non-deductible tax lines) of the draft
/// moves after the body, from the values captured before it.
pub(crate) async fn tax_lines_impl<T, F>(recs: &Records, container: &SyncContainer, body: F) -> OdooResult<T>
where
    F: Future<Output = OdooResult<T>>,
{
    let account_tax = recs.model("account.tax");
    // Python: `fake_base_line = AccountTax._prepare_base_line_for_taxes_computation(None)`
    let fake_base_line = ret_value(
        account_tax
            .call("_prepare_base_line_for_taxes_computation", &[Value::Bool(false)], &Object::new())
            .await?,
        "account.tax._prepare_base_line_for_taxes_computation",
    )?;
    let grouping_key = ret_value(
        account_tax
            .call("_prepare_base_line_grouping_key", &[fake_base_line.clone()], &Object::new())
            .await?,
        "account.tax._prepare_base_line_grouping_key",
    )?;
    let grouping_key_fields: Vec<String> = grouping_key
        .as_object()
        .map(|key| key.keys().cloned().collect())
        .ok_or_else(|| OdooError::internal("_prepare_base_line_grouping_key did not return a dict"))?;

    // Python: `moves_values_before` (account_move.py:3435).
    let moves_values_before: Vec<(Id, Object)> = {
        let mut values = Vec::new();
        for move_recs in container_records(container).iter() {
            let mut entry = Object::new();
            for field in ["currency_id", "partner_id", "move_type", "invoice_currency_rate", "invoice_date", "document_tax_mode"] {
                entry.insert(field.to_string(), get_value(&move_recs, field).await?);
            }
            values.push((move_recs.id()?, entry));
        }
        values
    };

    // Python: `base_lines_values_before` (account_move.py:3442).
    let mut base_lines_values_before: Vec<(Id, Vec<(Id, Object)>)> = Vec::new();
    for move_recs in container_records(container).iter() {
        let mut lines_values: Vec<(Id, Object)> = Vec::new();
        for line in get_base_lines(&move_recs).await?.iter() {
            let mut entry = Object::new();
            for field in base_line_tracked_fields(&line, &grouping_key_fields).await? {
                entry.insert(field.to_string(), get_value(&line, &field).await?);
            }
            lines_values.push((line.id()?, entry));
        }
        base_lines_values_before.push((move_recs.id()?, lines_values));
    }

    // Python: `tax_lines_values_before` (account_move.py:3452).
    let mut tax_lines_values_before: Vec<(Id, Vec<(Id, Object)>)> = Vec::new();
    for move_recs in container_records(container).iter() {
        let mut lines_values: Vec<(Id, Object)> = Vec::new();
        for line in get_tax_lines(&move_recs).await?.iter() {
            let mut entry = Object::new();
            for field in tax_line_tracked_fields(&line).await? {
                entry.insert(field.to_string(), get_value(&line, &field).await?);
            }
            lines_values.push((line.id()?, entry));
        }
        tax_lines_values_before.push((move_recs.id()?, lines_values));
    }

    let result = body.await?;

    let mut to_delete: Vec<Id> = Vec::new();
    let mut to_create: Vec<Object> = Vec::new();
    // Python: `grouped_update = defaultdict(set)` — keyed by
    // `(currency_id, frozendict(to_update))`; the port keeps entries and
    // compares the frozendict keys with Python equality.
    let mut grouped_update: Vec<(Value, Object, Vec<Id>)> = Vec::new();
    // The `record` entries of the tax results carry recordsets in Python; the
    // dynamic calls carry their ids (contract §13), resolved back on
    // `account.move.line` here.
    let line_model = recs.env().model("account.move.line");

    for move_recs in container_records(container).iter() {
        let state = move_recs.get("state").await?;
        if !state.py_eq(&v!("draft")) {
            continue;
        }
        let tax_lines = get_tax_lines(&move_recs).await?;
        let base_lines = get_base_lines(&move_recs).await?;
        let empty_lines: Vec<(Id, Object)> = Vec::new();
        let move_tax_lines_values_before = entry_of(&tax_lines_values_before, &move_recs.id()?).unwrap_or(&empty_lines);
        let move_base_lines_values_before = entry_of(&base_lines_values_before, &move_recs.id()?).unwrap_or(&empty_lines);

        let is_invoice = ret_value(
            move_recs.call("is_invoice", &[Value::Bool(true)], &Object::new()).await?,
            "is_invoice",
        )?;
        let round_from_tax_lines;
        if is_invoice.is_truthy()
            && (field_has_changed(&moves_values_before, &move_recs, "currency_id").await?
                || field_has_changed(&moves_values_before, &move_recs, "move_type").await?
                || field_has_changed(&moves_values_before, &move_recs, "document_tax_mode").await?)
        {
            // Changing the type of an invoice using 'switch to refund' feature or just changing the currency.
            round_from_tax_lines = Value::Bool(false);
        } else if move_base_lines_values_before.iter().any(|(line_id, values)| {
            values.get("tax_ids").map(Value::is_truthy).unwrap_or(false) && !base_lines.ids().contains(line_id)
        }) {
            // Removed a base line affecting the taxes.
            round_from_tax_lines = Value::from(any_field_has_changed(move_tax_lines_values_before, &tax_lines).await?);
        } else {
            // Python: `changed_lines := list(get_changed_lines(move_base_lines_values_before, base_lines))`
            let changed_lines = get_changed_lines(move_base_lines_values_before, &base_lines).await?;
            if !changed_lines.is_empty() {
                // A base line has been modified.
                let mut none_affects_taxes = true;
                for line in &changed_lines {
                    let line_tax_ids = line.recs("tax_ids").await?;
                    let before_tax_ids = entry_of(move_base_lines_values_before, &line.id()?)
                        .and_then(|entry| entry.get("tax_ids"))
                        .cloned()
                        .unwrap_or(Value::Bool(false));
                    if !line_tax_ids.is_empty() || before_tax_ids.is_truthy() {
                        none_affects_taxes = false;
                        break;
                    }
                }
                // Keep the tax lines amounts if an amount has been manually computed.
                let before_ids: Vec<Id> = move_tax_lines_values_before.iter().map(|(id, _)| id.clone()).collect();
                let mut manually_computed = before_ids != tax_lines.ids().to_vec();
                if !manually_computed {
                    'outer: for line in tax_lines.iter() {
                        let Some(before) = entry_of(move_tax_lines_values_before, &line.id()?) else { continue };
                        for fname in before.keys() {
                            if recs.env().is_protected(&field_key(line.model_name(), fname), &line)? {
                                manually_computed = true;
                                break 'outer;
                            }
                        }
                    }
                }
                round_from_tax_lines = Value::from(none_affects_taxes || manually_computed);

                // If the move has been created with all lines including the tax ones and the balance/amount_currency are provided on
                // base lines, we don't need to recompute anything.
                if round_from_tax_lines.is_truthy() {
                    let mut has_amount = false;
                    for line in &changed_lines {
                        for field in ["amount_currency", "balance"] {
                            if line.get(field).await?.is_truthy() {
                                has_amount = true;
                            }
                        }
                    }
                    if has_amount {
                        continue;
                    }
                }
            } else if field_has_changed(&moves_values_before, &move_recs, "invoice_currency_rate").await? {
                // Changing the rate should preserve the tax amounts in foreign currency but reapply the currency rate.
                round_from_tax_lines = v!("reapply_currency_rate");
            } else {
                continue;
            }
        }

        // Python: `base_lines_values, tax_lines_values = move._get_rounded_base_and_tax_lines(round_from_tax_lines=round_from_tax_lines)`
        let rounded = ret_value(
            move_recs
                .call(
                    "_get_rounded_base_and_tax_lines",
                    &[],
                    &vals! {"round_from_tax_lines": round_from_tax_lines.clone()},
                )
                .await?,
            "account.move._get_rounded_base_and_tax_lines",
        )?;
        let rounded_parts = rounded
            .as_slice()
            .filter(|parts| parts.len() == 2)
            .ok_or_else(|| OdooError::internal("_get_rounded_base_and_tax_lines did not return a pair"))?;
        let base_lines_values = rounded_parts[0].clone();
        let tax_lines_values = rounded_parts[1].clone();

        // Python: `AccountTax._add_accounting_data_in_base_lines_tax_details(base_lines_values, move.company_id, include_caba_tags=move.always_tax_exigible)`
        // mutates `base_lines_values` in place; the mutation cannot travel
        // back through the `Value` copy, so the integrator has to reconcile
        // this call with `_prepare_tax_lines` below (both live in the tax
        // units).
        let always_tax_exigible = move_recs.get("always_tax_exigible").await?;
        account_tax
            .call(
                "_add_accounting_data_in_base_lines_tax_details",
                &[
                    base_lines_values.clone(),
                    rec_ids_value_of(&move_recs.recs("company_id").await?)?,
                ],
                &vals! {"include_caba_tags": always_tax_exigible},
            )
            .await?;
        // Python: `tax_results = AccountTax._prepare_tax_lines(base_lines_values, move.company_id, tax_lines=tax_lines_values)`
        let tax_results_value = ret_value(
            account_tax
                .call(
                    "_prepare_tax_lines",
                    &[
                        base_lines_values.clone(),
                        rec_ids_value_of(&move_recs.recs("company_id").await?)?,
                    ],
                    &vals! {"tax_lines": tax_lines_values.clone()},
                )
                .await?,
            "account.tax._prepare_tax_lines",
        )?;
        let mut tax_results = tax_results_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_prepare_tax_lines did not return a dict"))?;
        let resolve_line = |value: &Value| -> Records { line_model.browse(super::ids_of_value(value)) };

        // Python: `non_deductible_tax_line = move.line_ids.filtered(lambda line: line.display_type == 'non_deductible_tax')`
        let non_deductible_tax_line = move_recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move {
                    let display_type = line.get("display_type").await?;
                    Ok(display_type.py_eq(&v!("non_deductible_tax")))
                })
            })
            .await?;

        // Python: `non_deductible_lines_values`
        let base_values = base_lines_values.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        let mut non_deductible_lines_values: Vec<&Object> = Vec::new();
        for line_values in &base_values {
            let Some(entry) = line_values.as_object() else { continue };
            let special_type = entry.get("special_type").map(Value::to_string).unwrap_or_default();
            if special_type == "non_deductible" && entry.get("tax_ids").map(Value::is_truthy).unwrap_or(false) {
                non_deductible_lines_values.push(entry);
            }
        }

        if non_deductible_lines_values.is_empty() && !non_deductible_tax_line.is_empty() {
            to_delete.push(non_deductible_tax_line.id()?);
        } else if !non_deductible_lines_values.is_empty() {
            let mut tax_amount = 0.0;
            let mut tax_amount_currency = 0.0;
            for line_values in &non_deductible_lines_values {
                let sign = line_values.get("sign").and_then(Value::as_f64).unwrap_or(0.0);
                let tax_details = line_values.get("tax_details").and_then(Value::as_object);
                let total_included = tax_details.and_then(|d| d.get("total_included")).and_then(Value::as_f64).unwrap_or(0.0);
                let total_excluded = tax_details.and_then(|d| d.get("total_excluded")).and_then(Value::as_f64).unwrap_or(0.0);
                let total_included_currency =
                    tax_details.and_then(|d| d.get("total_included_currency")).and_then(Value::as_f64).unwrap_or(0.0);
                let total_excluded_currency =
                    tax_details.and_then(|d| d.get("total_excluded_currency")).and_then(Value::as_f64).unwrap_or(0.0);
                tax_amount += -sign * (total_included - total_excluded);
                tax_amount_currency += -sign * (total_included_currency - total_excluded_currency);
            }

            // Update the non-deductible tax lines values
            // Python: `(non_deductible_tax_line.account_id or move.journal_id.non_deductible_account_id
            //           or move.journal_id.default_account_id).id`
            let journal = move_recs.recs("journal_id").await?;
            let account = {
                let line_account = non_deductible_tax_line.recs("account_id").await?;
                if !line_account.is_empty() {
                    line_account
                } else {
                    let non_deductible = journal.recs("non_deductible_account_id").await?;
                    if !non_deductible.is_empty() {
                        non_deductible
                    } else {
                        journal.recs("default_account_id").await?
                    }
                }
            };
            let max_sequence = move_recs
                .recs("line_ids")
                .await?
                .mapped("sequence")
                .await?
                .iter()
                .filter_map(Value::as_i64)
                .max()
                .ok_or_else(|| OdooError::internal("max() arg is an empty sequence"))?;
            let non_deductable_tax_line_values = vals! {
                "move_id": move_recs.id()?.to_value(),
                "account_id": m2o_id_of(&account),
                "display_type": "non_deductible_tax",
                "name": "private part (taxes)",
                "balance": tax_amount,
                "amount_currency": tax_amount_currency,
                "sequence": max_sequence + 1,
            };
            if !non_deductible_tax_line.is_empty() {
                // Python: `tax_results['tax_lines_to_update'].append(({'record': non_deductible_tax_line},
                //            'unused_grouping_key', {'amount_currency': ..., 'balance': ...}))`
                tax_results
                    .entry("tax_lines_to_update".to_string())
                    .or_insert_with(|| v!([]))
                    .push(Value::Tuple(vec![
                        Value::Object(vals! {"record": rec_ids_value_of(&non_deductible_tax_line)?}),
                        v!("unused_grouping_key"),
                        Value::Object(vals! {
                            "amount_currency": non_deductable_tax_line_values.get("amount_currency").cloned().unwrap_or(Value::Null),
                            "balance": non_deductable_tax_line_values.get("balance").cloned().unwrap_or(Value::Null),
                        }),
                    ]));
            } else {
                to_create.push(non_deductable_tax_line_values);
            }
        }

        // Python: `for base_line, to_update in tax_results['base_lines_to_update']:`
        for pair in tax_results
            .get("base_lines_to_update")
            .and_then(Value::as_slice)
            .map(<[Value]>::to_vec)
            .unwrap_or_default()
        {
            let parts = pair
                .as_slice()
                .filter(|parts| parts.len() == 2)
                .ok_or_else(|| OdooError::internal("base_lines_to_update entries must be pairs"))?;
            let base_line = parts[0]
                .as_object()
                .ok_or_else(|| OdooError::internal("base_lines_to_update entries must start with a base line dict"))?;
            let line = resolve_line(base_line.get("record").unwrap_or(&Value::Bool(false)));
            let to_update = parts[1].as_object().cloned().unwrap_or_default();
            if is_write_needed(&line, &to_update).await? {
                // Python: `grouped_update[line.currency_id.id, frozendict(to_update)].add(line.id)`
                let currency_id = m2o_id_of(&line.recs("currency_id").await?);
                add_grouped_update(&mut grouped_update, currency_id, to_update, line.id()?);
            }
        }

        // Python: `for tax_line_vals in tax_results['tax_lines_to_delete']: to_delete.append(tax_line_vals['record'].id)`
        for tax_line_vals in tax_results
            .get("tax_lines_to_delete")
            .and_then(Value::as_slice)
            .map(<[Value]>::to_vec)
            .unwrap_or_default()
        {
            let record = tax_line_vals
                .as_object()
                .and_then(|entry| entry.get("record"))
                .ok_or_else(|| OdooError::internal("tax_lines_to_delete entries must carry a 'record'"))?;
            to_delete.push(resolve_line(record).id()?);
        }

        // Python: `for tax_line_vals in tax_results['tax_lines_to_add']:`
        for tax_line_vals in tax_results
            .get("tax_lines_to_add")
            .and_then(Value::as_slice)
            .map(<[Value]>::to_vec)
            .unwrap_or_default()
        {
            let mut vals = tax_line_vals
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("tax_lines_to_add entries must be dicts"))?;
            vals.insert("display_type".to_string(), v!("tax"));
            vals.insert("move_id".to_string(), move_recs.id()?.to_value());
            to_create.push(vals);
        }

        // Python: `for tax_line_vals, _grouping_key, to_update in tax_results['tax_lines_to_update']:`
        for triple in tax_results
            .get("tax_lines_to_update")
            .and_then(Value::as_slice)
            .map(<[Value]>::to_vec)
            .unwrap_or_default()
        {
            let parts = triple
                .as_slice()
                .filter(|parts| parts.len() == 3)
                .ok_or_else(|| OdooError::internal("tax_lines_to_update entries must be triples"))?;
            let line = resolve_line(
                parts[0]
                    .as_object()
                    .and_then(|entry| entry.get("record"))
                    .unwrap_or(&Value::Bool(false)),
            );
            let to_update = parts[2].as_object().cloned().unwrap_or_default();
            if is_write_needed(&line, &to_update).await? {
                let currency_id = m2o_id_of(&line.recs("currency_id").await?);
                add_grouped_update(&mut grouped_update, currency_id, to_update, line.id()?);
            }
        }
    }

    if !grouped_update.is_empty() {
        // Need to use currency_id as a key to avoid writing with multiple currencies
        for (_currency_id, values, lines) in grouped_update {
            line_model.browse(lines).write(values).await?;
        }
    }
    if !to_delete.is_empty() {
        line_model
            .browse(to_delete)
            .with_context(vals! {"dynamic_unlink": true})
            .unlink()
            .await?;
    }
    if !to_create.is_empty() {
        line_model.create(to_create).await?;
    }
    Ok(result)
}

odoo_orm::method! {
    /// `_sync_tax_lines(container)` — `@contextmanager` (account_move.py:3389).
    /// The yield protocol has no representation in the `method!` calling
    /// convention; the ported logic is [`tax_lines_impl`] (the in-unit
    /// callers use it).
    pub(crate) async fn _sync_tax_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): account_move.py:3389 @contextmanager: the yield protocol has no representation in the method! calling convention; \
             the ported logic is sync_tax::tax_lines_impl"
        )
    }
}

// ---------------------------------------------------------------------------
// `_sync_non_deductible_base_lines` (account_move.py:3600).
// ---------------------------------------------------------------------------

/// A Python `Counter` over the product line keys: the key is the 5-tuple
/// `(name, price_subtotal, tax_ids, deductible_percentage, account_id)`, the
/// port keeps `(key, count)` pairs compared with Python equality.
type Counter = Vec<(Vec<Value>, usize)>;

fn counter_add(counter: &mut Counter, key: Vec<Value>) {
    match counter.iter_mut().find(|(existing, _)| {
        existing.len() == key.len() && existing.iter().zip(&key).all(|(a, b)| a.py_eq(b))
    }) {
        Some((_, count)) => *count += 1,
        None => counter.push((key, 1)),
    }
}

/// `counter_a - counter_b` (Python `Counter` subtraction): the occurrences of
/// `a` minus those present in `b`.
fn counter_difference(a: &Counter, b: &Counter) -> Counter {
    let mut result: Counter = Vec::new();
    for (key, count) in a {
        let other = b
            .iter()
            .find(|(other_key, _)| other_key.len() == key.len() && other_key.iter().zip(key).all(|(x, y)| x.py_eq(y)))
            .map(|(_, count)| *count)
            .unwrap_or(0);
        let remaining = count.saturating_sub(other);
        if remaining > 0 {
            result.push((key.clone(), remaining));
        }
    }
    result
}

/// `has_non_deductible_lines(move)` (account_move.py:3601).
async fn has_non_deductible_lines(move_recs: &Records) -> OdooResult<bool> {
    let state = move_recs.get("state").await?;
    if !state.py_eq(&v!("draft")) {
        return Ok(false);
    }
    let is_purchase = ret_value(
        move_recs.call("is_purchase_document", &[Value::Bool(true)], &Object::new()).await?,
        "is_purchase_document",
    )?;
    if !is_purchase.is_truthy() {
        return Ok(false);
    }
    let any_below_one = move_recs
        .recs("line_ids")
        .await?
        .filtered(|line| {
            Box::pin(async move {
                let display_type = line.get("display_type").await?;
                let percentage = line.get("deductible_percentage").await?.to_f64().unwrap_or(1.0);
                Ok(display_type.py_eq(&v!("product")) && percentage < 1.0)
            })
        })
        .await?;
    Ok(!any_below_one.is_empty())
}

/// The Counter key of a product line: `(name, price_subtotal, tax_ids,
/// deductible_percentage, account_id)` — the recordsets carry their ids
/// (`False` when empty), like every dynamic-call value.
async fn product_line_key(line: &Records) -> OdooResult<Vec<Value>> {
    Ok(vec![
        line.get("name").await?,
        line.get("price_subtotal").await?,
        rec_ids_value_of(&line.recs("tax_ids").await?)?,
        line.get("deductible_percentage").await?,
        rec_ids_value_of(&line.recs("account_id").await?)?,
    ])
}

/// The `Counter` of the product lines of a move (account_move.py:3610).
async fn product_lines_counter(move_recs: &Records) -> OdooResult<Counter> {
    let mut counter: Counter = Vec::new();
    for line in move_recs.recs("line_ids").await?.iter() {
        let display_type = line.get("display_type").await?;
        if !display_type.py_eq(&v!("product")) {
            continue;
        }
        counter_add(&mut counter, product_line_key(&line).await?);
    }
    Ok(counter)
}

/// `_sync_non_deductible_base_lines(container)` (account_move.py:3600): the
/// context manager rebuilding the non-deductible lines of the purchase
/// documents after the body.
pub(crate) async fn non_deductible_base_lines_impl<T, F>(
    recs: &Records,
    container: &SyncContainer,
    body: F,
) -> OdooResult<T>
where
    F: Future<Output = OdooResult<T>>,
{
    // Collect data to avoid recomputing value unecessarily
    let mut product_lines_before: Vec<(Id, Counter)> = Vec::new();
    for move_recs in container_records(container).iter() {
        product_lines_before.push((move_recs.id()?, product_lines_counter(&move_recs).await?));
    }

    let result = body.await?;

    let line_model = recs.env().model("account.move.line");
    let mut to_delete: Vec<Id> = Vec::new();
    let mut to_create: Vec<Object> = Vec::new();
    for move_recs in container_records(container).iter() {
        let product_lines_now = product_lines_counter(&move_recs).await?;
        let empty_counter: Counter = Vec::new();
        let before = entry_of(&product_lines_before, &move_recs.id()?).unwrap_or(&empty_counter);
        // Python: `bool(before - now or now - before)`
        let has_changed_product_lines =
            !counter_difference(before, &product_lines_now).is_empty()
                || !counter_difference(&product_lines_now, before).is_empty();
        if !has_changed_product_lines {
            // No difference between before and now, then nothing to do
            continue;
        }

        let non_deductible_base_lines = move_recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move {
                    let display_type = line.get("display_type").await?.to_string();
                    Ok(matches!(display_type.as_str(), "non_deductible_product" | "non_deductible_product_total"))
                })
            })
            .await?;
        to_delete.extend(non_deductible_base_lines.ids().iter().cloned());

        if !has_non_deductible_lines(&move_recs).await? {
            continue;
        }

        let mut non_deductible_base_total = 0.0;
        let mut non_deductible_base_currency_total = 0.0;

        let sign = move_recs.get("direction_sign").await?.to_f64().unwrap_or(0.0);
        let rate = move_recs.get("invoice_currency_rate").await?.to_f64().unwrap_or(0.0);

        let product_lines = move_recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move {
                    let display_type = line.get("display_type").await?;
                    Ok(display_type.py_eq(&v!("product")))
                })
            })
            .await?;
        for line in product_lines.iter() {
            let deductible_percentage = line.get("deductible_percentage").await?.to_f64().unwrap_or(1.0);
            if float_compare(deductible_percentage, 1.0, Some(4), None)? == 0 {
                continue;
            }
            let percentage = 1.0 - deductible_percentage;
            let price_subtotal = line.get("price_subtotal").await?.to_f64().unwrap_or(0.0);
            let currency = line.recs("currency_id").await?;
            let company_currency = line.recs("company_currency_id").await?;
            // Python: `line.currency_id.round(sign * line.price_subtotal * percentage)`
            let non_deductible_base_currency = ret_value(
                currency
                    .call("round", &[Value::from(sign * price_subtotal * percentage)], &Object::new())
                    .await?,
                "res.currency.round",
            )?
            .to_f64()
            .unwrap_or(0.0);
            // Python: `line.company_currency_id.round(non_deductible_base_currency / rate) if rate else 0.0`
            let non_deductible_base = if rate != 0.0 {
                ret_value(
                    company_currency
                        .call("round", &[Value::from(non_deductible_base_currency / rate)], &Object::new())
                        .await?,
                    "res.currency.round",
                )?
                .to_f64()
                .unwrap_or(0.0)
            } else {
                0.0
            };
            non_deductible_base_total += non_deductible_base;
            non_deductible_base_currency_total += non_deductible_base_currency;

            // Python: `line.tax_ids.filtered(lambda tax: tax.amount_type != 'fixed').ids`
            let non_fixed_taxes = line
                .recs("tax_ids")
                .await?
                .filtered(|tax| {
                    Box::pin(async move {
                        let amount_type = tax.get("amount_type").await?;
                        Ok(!amount_type.py_eq(&v!("fixed")))
                    })
                })
                .await?;
            to_create.push(vals! {
                "move_id": move_recs.id()?.to_value(),
                "account_id": m2o_id_of(&line.recs("account_id").await?),
                "display_type": "non_deductible_product",
                "name": line.get("name").await?,
                "balance": -1.0 * non_deductible_base,
                "amount_currency": -1.0 * non_deductible_base_currency,
                "tax_ids": Value::from_vec([Value::Tuple(vec![
                    Value::Int(Command::Set.code()),
                    Value::Int(0),
                    Value::from_vec(non_fixed_taxes.int_ids()?),
                ])]),
                "sequence": line.get("sequence").await?.to_i64().unwrap_or(0) + 1,
            });
        }

        // Python: `(move.journal_id.non_deductible_account_id or move.journal_id.default_account_id).id`
        let journal = move_recs.recs("journal_id").await?;
        let account = {
            let non_deductible = journal.recs("non_deductible_account_id").await?;
            if !non_deductible.is_empty() {
                non_deductible
            } else {
                journal.recs("default_account_id").await?
            }
        };
        let max_sequence = move_recs
            .recs("line_ids")
            .await?
            .mapped("sequence")
            .await?
            .iter()
            .filter_map(Value::as_i64)
            .max()
            .ok_or_else(|| OdooError::internal("max() arg is an empty sequence"))?;
        to_create.push(vals! {
            "move_id": move_recs.id()?.to_value(),
            "account_id": m2o_id_of(&account),
            "display_type": "non_deductible_product_total",
            "name": "private part",
            "balance": non_deductible_base_total,
            "amount_currency": non_deductible_base_currency_total,
            "tax_ids": Value::from_vec([Value::Tuple(vec![Value::Int(Command::Clear.code()), Value::Int(0)])]),
            "sequence": max_sequence + 1,
        });
    }

    while !to_create.is_empty() && !to_delete.is_empty() {
        let line_data = to_create.pop().expect("checked above");
        let line_id = to_delete.pop().expect("checked above");
        line_model.browse(vec![line_id]).write(line_data).await?;
    }
    if !to_create.is_empty() {
        line_model.create(to_create).await?;
    }
    if !to_delete.is_empty() {
        line_model
            .browse(to_delete)
            .with_context(vals! {"dynamic_unlink": true})
            .unlink()
            .await?;
    }
    Ok(result)
}

odoo_orm::method! {
    /// `_sync_non_deductible_base_lines(container)` — `@contextmanager`
    /// (account_move.py:3600). The yield protocol has no representation in
    /// the `method!` calling convention; the ported logic is
    /// [`non_deductible_base_lines_impl`] (the in-unit callers use it).
    pub(crate) async fn _sync_non_deductible_base_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): account_move.py:3600 @contextmanager: the yield protocol has no representation in the method! calling convention; \
             the ported logic is sync_tax::non_deductible_base_lines_impl"
        )
    }
}
// ---------------------------------------------------------------------------
// Tests: the `Counter` helpers of `_sync_non_deductible_base_lines`
// (account_move.py:3610) — multiset addition and subtraction over the product
// line keys.
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_counter_add_accumulates_equal_keys() {
        let mut counter: Counter = Vec::new();
        counter_add(&mut counter, vec![v!("name"), Value::Int(1)]);
        counter_add(&mut counter, vec![v!("name"), Value::Int(1)]);
        counter_add(&mut counter, vec![v!("other"), Value::Int(2)]);
        assert_eq!(counter.len(), 2);
        assert_eq!(counter[0].1, 2);
        assert_eq!(counter[1].1, 1);
    }

    #[test]
    fn test_counter_difference_subtracts_occurrences() {
        // Python: `before - now` — the occurrences of `before` missing from `now`
        let before: Counter = vec![
            (vec![v!("a")], 2),
            (vec![v!("b")], 1),
        ];
        let now: Counter = vec![(vec![v!("a")], 1)];
        let diff = counter_difference(&before, &now);
        assert_eq!(diff.len(), 2);
        assert_eq!(diff[0], (vec![v!("a")], 1));
        assert_eq!(diff[1], (vec![v!("b")], 1));
        // an empty `now` keeps `before` whole (the `before - Counter()` branch)
        let diff = counter_difference(&before, &Vec::new());
        assert_eq!(diff.len(), 2);
    }
}
