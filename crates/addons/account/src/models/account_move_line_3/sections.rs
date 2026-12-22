//! The section/subsection rendering of `account.move.line`
//! (`odoo/addons/account/models/account_move_line.py` lines 3952-4124): the
//! formatted dicts the invoice report builds for the section lines, their
//! children and the tax-wise collapsed summaries.

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::method;
use odoo_orm::records::Records;

use super::helpers::{call_value, command_triple, ids_value, recs_of_value, val_f64};

// ---------------------------------------------------------------------------
// Shared helpers.
// ---------------------------------------------------------------------------

/// The key the taxes of a line group under (Python groups by the `tax_ids`
/// recordsets; equal recordsets are the ones with the same id set).
fn taxes_key(taxes: &Records) -> String {
    let mut ids: Vec<i64> = taxes.ids().iter().filter_map(Id::as_i64).collect();
    ids.sort_unstable();
    ids.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(",")
}

/// Python `groupby(lines, key=lambda l: l.tax_ids)`: the consecutive groups of
/// lines sharing the same taxes, as (taxes recordset, lines recordset) pairs.
async fn group_by_tax_ids(recs: &Records, lines: &Records) -> OdooResult<Vec<(Records, Records)>> {
    let mut groups: Vec<(String, Vec<Id>, Vec<Id>)> = Vec::new(); // key, tax ids, line ids
    for line in lines.iter() {
        let taxes = line.recs("tax_ids").await?;
        let key = taxes_key(&taxes);
        match groups.last_mut() {
            Some((last_key, _, line_ids)) if *last_key == key => {
                line_ids.push(line.ids().first().expect("a record of the recordset").clone());
            }
            _ => groups.push((
                key,
                taxes.ids().to_vec(),
                vec![line.ids().first().expect("a record of the recordset").clone()],
            )),
        }
    }
    Ok(groups
        .into_iter()
        .map(|(_key, tax_ids, line_ids)| (recs.model("account.tax").browse(tax_ids), recs.browse(line_ids)))
        .collect())
}

/// The body of `_get_aml_vals(hide_taxes)` (account_move_line.py:3980). The
/// recordset entries travel as ids (contract §14).
pub(crate) async fn get_aml_vals_impl(recs: &Records, hide_taxes: bool) -> OdooResult<Value> {
    recs.ensure_one()?;
    let product_id = recs.recs("product_id").await?;
    let product_uom_id = recs.recs("product_uom_id").await?;
    let mut taxes = Vec::new();
    if !hide_taxes {
        for tax in recs.recs("tax_ids").await?.iter() {
            let tax_label = tax.get("tax_label").await?;
            if tax_label.is_truthy() {
                taxes.push(tax_label);
            }
        }
    }
    Ok(Value::Object(vals! {
        "label": recs.get("label").await?,
        "product": ids_value(&product_id),
        "taxes": Value::from_vec(taxes),
        "price_subtotal": recs.get("price_subtotal").await?,
        "price_total": recs.get("price_total").await?,
        "display_type": recs.get("display_type").await?,
        "quantity": recs.get("quantity").await?,
        "line_uom": ids_value(&product_uom_id),
        "product_uom": ids_value(&product_id.recs("uom_id").await?),
        "discount": recs.get("discount").await?,
    }))
}

method! {
    /// `_get_aml_vals(hide_taxes)` (account_move_line.py:3980).
    pub async fn _get_aml_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let hide_taxes: bool = p.get("hide_taxes", false)?;
        p.done()?;
        Ok(Ret::Value(get_aml_vals_impl(recs, hide_taxes).await?))
    }
}

// ---------------------------------------------------------------------------
// `_check_edi_line_tax_required` / `_filter_aml_lot_valuation`
// (account_move_line.py:3952, 3973).
// ---------------------------------------------------------------------------

method! {
    /// `_check_edi_line_tax_required()` (account_move_line.py:3952).
    pub async fn _check_edi_line_tax_required(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let product_type = recs.recs("product_id").await?.get("type").await?;
        Ok(Ret::Value(Value::Bool(product_type != v!("combo"))))
    }
}

method! {
    /// `_get_aml_values(**kwargs)` (account_move_line.py:3955): the values to
    /// build a new aml out of this one.
    pub async fn _get_aml_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        recs.ensure_one()?;
        let (_rest_args, mut rest_kwargs) = p.remaining();
        // 'tax_ids': [Command.set(self.tax_ids.ids)] + kwargs.pop('tax_ids', [])
        let extra_tax_ids = rest_kwargs.shift_remove("tax_ids");
        let tax_ids = recs.recs("tax_ids").await?;
        let tax_tag_ids = recs.recs("tax_tag_ids").await?;
        let mut tax_ids_commands = vec![command_triple(
            Command::Set,
            0,
            Value::from_vec(tax_ids.ids().iter().filter_map(Id::as_i64).map(Value::Int)),
        )];
        if let Some(extra) = extra_tax_ids {
            if let Some(items) = extra.as_slice() {
                tax_ids_commands.extend(items.iter().cloned());
            }
        }
        let mut values = vals! {
            "name": recs.get("name").await?,
            "account_id": ids_value(&recs.recs("account_id").await?),
            "currency_id": ids_value(&recs.recs("currency_id").await?),
            "amount_currency": recs.get("amount_currency").await?,
            "balance": recs.get("balance").await?,
            "reconcile_model_id": ids_value(&recs.recs("reconcile_model_id").await?),
            "analytic_distribution": recs.get("analytic_distribution").await?,
            "tax_repartition_line_id": ids_value(&recs.recs("tax_repartition_line_id").await?),
            "tax_ids": Value::from_vec(tax_ids_commands),
            "tax_tag_ids": Value::from_vec(vec![command_triple(
                Command::Set,
                0,
                Value::from_vec(tax_tag_ids.ids().iter().filter_map(Id::as_i64).map(Value::Int)),
            )]),
            "group_tax_id": ids_value(&recs.recs("group_tax_id").await?),
            "partner_id": ids_value(&recs.recs("partner_id").await?),
        };
        // **kwargs
        for (key, value) in rest_kwargs {
            values.insert(key, value);
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

method! {
    /// `_filter_aml_lot_valuation()` (account_move_line.py:3973): filter the
    /// aml taken into account when computing the invoiced lot value in
    /// `get_invoiced_lot_values`. Intended to be overriden in localization.
    pub async fn _filter_aml_lot_valuation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let move_id = recs.recs("move_id").await?;
        let keep = move_id.get("state").await? == v!("posted")
            || move_id.get("payment_state").await? == v!("invoicing_legacy");
        Ok(Ret::Value(Value::Bool(keep)))
    }
}

// ---------------------------------------------------------------------------
// `_get_collapsed_lines` (account_move_line.py:3995).
// ---------------------------------------------------------------------------

method! {
    /// `_get_collapsed_lines(children_lines)` (account_move_line.py:3995): a
    /// tax-wise summary when `collapse_composition` is enabled. Group product
    /// lines by their tax ids and return one entry per group.
    pub async fn _get_collapsed_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let children_lines_value: Value = p.get("children_lines", Value::Null)?;
        p.done()?;
        let children_lines = recs_of_value(&children_lines_value, recs);
        let product_lines = children_lines
            .filtered(|line| {
                Box::pin(async move { Ok(line.get("display_type").await? == v!("product")) })
            })
            .await?;
        let mut result: Vec<Value> = Vec::new();
        let label = recs.get("label").await?;
        for (taxes, lines) in group_by_tax_ids(recs, &product_lines).await? {
            let mut tax_labels = Vec::new();
            for tax in taxes.iter() {
                let tax_label = tax.get("tax_label").await?;
                if tax_label.is_truthy() {
                    tax_labels.push(tax_label);
                }
            }
            let subtotal = sum_of_field(&lines, "price_subtotal").await?;
            let total = sum_of_field(&lines, "price_total").await?;
            if is_zero_amount(subtotal) && is_zero_amount(total) && tax_labels.is_empty() {
                continue;
            }
            result.push(Value::Object(vals! {
                "label": label.clone(),
                "taxes": Value::from_vec(tax_labels),
                "price_subtotal": Value::from(subtotal),
                "price_total": Value::from(total),
                "display_type": "product",
                "quantity": 1,
                "line_uom": Value::Bool(false),
                "product_uom": Value::Bool(false),
                "discount": 0.0,
            }));
        }
        if result.is_empty() {
            result.push(Value::Object(vals! {
                "label": label,
                "taxes": v!([]),
                "price_subtotal": 0.0,
                "price_total": 0.0,
                "display_type": "product",
                "quantity": 0,
                "line_uom": Value::Bool(false),
                "product_uom": Value::Bool(false),
                "discount": 0.0,
            }));
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

// ---------------------------------------------------------------------------
// `_get_subsection_lines` (account_move_line.py:4032).
// ---------------------------------------------------------------------------

method! {
    /// `_get_subsection_lines(subsection_line, children_lines)`
    /// (account_move_line.py:4032).
    pub async fn _get_subsection_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let subsection_line_value: Value = p.get("subsection_line", Value::Null)?;
        let children_lines_value: Value = p.get("children_lines", Value::Null)?;
        p.done()?;
        let subsection_line = recs_of_value(&subsection_line_value, recs);
        let children_lines = recs_of_value(&children_lines_value, recs);
        let result = get_subsection_lines_impl(recs, &subsection_line, &children_lines).await?;
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

/// The body of `_get_subsection_lines` (account_move_line.py:4032).
pub(crate) async fn get_subsection_lines_impl(
    recs: &Records,
    subsection_line: &Records,
    children_lines: &Records,
) -> OdooResult<Vec<Value>> {
    let subsection = subsection_line.clone();
    let lines_in_subsection = children_lines
        .filtered(|line| {
            let subsection = subsection.clone();
            Box::pin(async move { Ok(&line.recs("parent_id").await? == &subsection) })
        })
        .await?;
    let self_collapse = recs.get("collapse_composition").await?.is_truthy();
    let subsection_collapse = subsection_line.get("collapse_composition").await?.is_truthy();
    let subsection_name = subsection_line.get("name").await?;
    let mut result: Vec<Value> = Vec::new();
    for (taxes, lines) in group_by_tax_ids(recs, &lines_in_subsection).await? {
        let mut tax_labels = Vec::new();
        for tax in taxes.iter() {
            let tax_label = tax.get("tax_label").await?;
            if tax_label.is_truthy() {
                tax_labels.push(tax_label);
            }
        }
        let subtotal = sum_of_field(&lines, "price_subtotal").await?;
        let total = sum_of_field(&lines, "price_total").await?;
        if is_zero_amount(subtotal) && is_zero_amount(total) && tax_labels.is_empty() {
            continue;
        }
        if subsection_collapse || self_collapse {
            result.push(Value::Object(vals! {
                "label": subsection_name.clone(),
                "product": Value::Bool(false),
                "taxes": Value::from_vec(tax_labels),
                "price_subtotal": Value::from(subtotal),
                "price_total": Value::from(total),
                "display_type": "product",
                "quantity": 1,
                "line_uom": Value::Bool(false),
                "product_uom": Value::Bool(false),
                "discount": 0.0,
            }));
        } else {
            // add the subsection
            let mut subsection_vals = match get_aml_vals_impl(subsection_line, true).await? {
                Value::Object(values) => values,
                _ => return Err(OdooError::internal("_get_aml_vals did not return a dict")),
            };
            subsection_vals.insert("product".to_string(), Value::Bool(false));
            subsection_vals.insert("price_subtotal".to_string(), Value::from(subtotal));
            subsection_vals.insert("price_total".to_string(), Value::from(total));
            result.push(Value::Object(subsection_vals));
            // add the subsection children lines
            for line in lines.iter() {
                result.push(get_aml_vals_impl(&line, false).await?);
            }
        }
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// `_get_detailed_lines` / `_get_child_lines` (account_move_line.py:4069-4112).
// ---------------------------------------------------------------------------

method! {
    /// `_get_detailed_lines(children_lines, direct_children_lines,
    /// subsection_lines)` (account_move_line.py:4069).
    pub async fn _get_detailed_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let children_lines_value: Value = p.get("children_lines", Value::Null)?;
        let direct_children_lines_value: Value = p.get("direct_children_lines", Value::Null)?;
        let subsection_lines_value: Value = p.get("subsection_lines", Value::Null)?;
        p.done()?;
        let children_lines = recs_of_value(&children_lines_value, recs);
        let direct_children_lines = recs_of_value(&direct_children_lines_value, recs);
        let subsection_lines = recs_of_value(&subsection_lines_value, recs);
        let result = get_detailed_lines_impl(recs, &children_lines, &direct_children_lines, &subsection_lines).await?;
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

/// The body of `_get_detailed_lines` (account_move_line.py:4069).
pub(crate) async fn get_detailed_lines_impl(
    recs: &Records,
    children_lines: &Records,
    direct_children_lines: &Records,
    subsection_lines: &Records,
) -> OdooResult<Vec<Value>> {
    let label = recs.get("label").await?;
    let section_subtotal = sum_of_field(children_lines, "price_subtotal").await?;
    let section_total = sum_of_field(children_lines, "price_total").await?;
    // section summary
    let mut result: Vec<Value> = vec![Value::Object(vals! {
        "label": label.clone(),
        "product": Value::Bool(false),
        "taxes": v!([]),
        "price_subtotal": Value::from(section_subtotal),
        "price_total": Value::from(section_total),
        "display_type": recs.get("display_type").await?,
        "quantity": 0,
        "line_uom": Value::Bool(false),
        "product_uom": Value::Bool(false),
        "discount": 0.0,
    })];
    // direct children
    for line in direct_children_lines.iter() {
        result.push(get_aml_vals_impl(&line, false).await?);
    }
    // subsection groups
    for subsection_line in subsection_lines.iter() {
        result.extend(get_subsection_lines_impl(recs, &subsection_line, children_lines).await?);
    }
    if result.is_empty() {
        result.push(Value::Object(vals! {
            "label": label,
            "taxes": v!([]),
            "price_subtotal": 0.0,
            "price_total": 0.0,
            "quantity": 0,
            "display_type": "product",
        }));
    }
    Ok(result)
}

method! {
    /// `_get_child_lines()` (account_move_line.py:4101): a formatted list of
    /// dicts representing the child lines of the given section or subsection.
    pub async fn _get_child_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let self_recs = recs.clone();
        // children_lines = self.move_id.invoice_line_ids.filtered(
        //     lambda l: self in {l.parent_id, l.parent_id.parent_id}).sorted('sequence')
        let invoice_line_ids = recs.recs("move_id").await?.recs("invoice_line_ids").await?;
        let children_lines = invoice_line_ids
            .filtered(|line| {
                let self_recs = self_recs.clone();
                Box::pin(async move {
                    let parent = line.recs("parent_id").await?;
                    let grand_parent = parent.recs("parent_id").await?;
                    Ok(&parent == &self_recs || &grand_parent == &self_recs)
                })
            })
            .await?
            .sorted(Some("sequence"), false)
            .await?;
        let subsection_lines = children_lines
            .filtered(|line| {
                Box::pin(async move { Ok(line.get("display_type").await? == v!("line_subsection")) })
            })
            .await?;
        let self_recs = recs.clone();
        let direct_children_lines = children_lines
            .filtered(|line| {
                let self_recs = self_recs.clone();
                Box::pin(async move {
                    let parent = line.recs("parent_id").await?;
                    Ok(&parent == &self_recs && line.get("display_type").await? != v!("line_subsection"))
                })
            })
            .await?;

        if recs.get("collapse_composition").await?.is_truthy()
            && {
                let display_type = recs.get("display_type").await?;
                display_type == v!("line_section") || display_type == v!("line_subsection")
            }
        {
            let collapsed = call_value(
                recs.call("_get_collapsed_lines", &[ids_value(&children_lines)], &Object::new()).await?,
                "_get_collapsed_lines",
            )?;
            return Ok(Ret::Value(collapsed));
        }
        let detailed = call_value(
            recs
                .call(
                    "_get_detailed_lines",
                    &[ids_value(&children_lines), ids_value(&direct_children_lines), ids_value(&subsection_lines)],
                    &Object::new(),
                )
                .await?,
            "_get_detailed_lines",
        )?;
        Ok(Ret::Value(detailed))
    }
}

// ---------------------------------------------------------------------------
// The section totals (account_move_line.py:4114-4124).
// ---------------------------------------------------------------------------

method! {
    /// `get_section_subtotal()` (account_move_line.py:4114).
    pub async fn get_section_subtotal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let section_lines = get_section_lines_impl(recs).await?;
        Ok(Ret::Value(Value::from(sum_of_field(&section_lines, "price_subtotal").await?)))
    }
}

method! {
    /// `get_section_total()` (account_move_line.py:4118).
    pub async fn get_section_total(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let section_lines = get_section_lines_impl(recs).await?;
        Ok(Ret::Value(Value::from(sum_of_field(&section_lines, "price_total").await?)))
    }
}

method! {
    /// `_get_section_lines()` (account_move_line.py:4122).
    pub async fn _get_section_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(get_section_lines_impl(recs).await?))
    }
}

/// The body of `_get_section_lines` (account_move_line.py:4122):
/// `self.move_id.invoice_line_ids.filtered(self._is_line_in_section)` — the
/// bound method of `product.catalog.line.mixin` is called line by line
/// through the dynamic dispatch.
async fn get_section_lines_impl(recs: &Records) -> OdooResult<Records> {
    recs.ensure_one()?;
    let invoice_line_ids = recs.recs("move_id").await?.recs("invoice_line_ids").await?;
    invoice_line_ids
        .filtered(|line| {
            Box::pin(async move {
                let ret = line.call("_is_line_in_section", &[ids_value(&line)], &Object::new()).await?;
                Ok(call_value(ret, "_is_line_in_section")?.is_truthy())
            })
        })
        .await
}

// ---------------------------------------------------------------------------
// Local sum / zero helpers (Python `sum(...)` over float fields).
// ---------------------------------------------------------------------------

/// Python `sum(lines.mapped(field))` over a float field.
async fn sum_of_field(lines: &Records, field: &str) -> OdooResult<f64> {
    let mut total = 0.0f64;
    for value in lines.mapped(field).await? {
        total += val_f64(&value, field)?;
    }
    Ok(total)
}

/// Python `not subtotal and not total`: the falsiness of a float.
fn is_zero_amount(value: f64) -> bool {
    value == 0.0
}
