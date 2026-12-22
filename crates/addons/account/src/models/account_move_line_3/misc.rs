//! The misc helpers of `account.move.line`
//! (`odoo/addons/account/models/account_move_line.py` lines 3796-3950): the
//! integrity-hash field lists, the reconciled-lines lookups, the attachment
//! domains, the tax exigibility domain, the invoiced quantities, the lock-date
//! protected fields, the import templates and the EDI export preparation.

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::method;
use odoo_orm::records::Records;

use super::helpers::{
    call_value, ids_of_value, ids_value, record_key, recs_of_value, val_f64, MAX_HASH_VERSION,
};

/// Python `.ids` of a recordset as an array `Value` (the `('res_id', 'in', ...)
/// domain values); the database ids only, possibly empty.
fn ids_list_value(recs: &Records) -> Value {
    Value::from_vec(recs.ids().iter().filter_map(Id::as_i64).map(Value::Int))
}

// ---------------------------------------------------------------------------
// `_get_integrity_hash_fields` (account_move_line.py:3796).
// ---------------------------------------------------------------------------

method! {
    /// `_get_integrity_hash_fields()` (account_move_line.py:3796): the field
    /// names covered by the inalterability hash. Use the new hash version by
    /// default, but keep the old one for backward compatibility when
    /// generating the integrity report.
    pub async fn _get_integrity_hash_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let hash_version = recs
            .env()
            .context()
            .get("hash_version")
            .cloned()
            .unwrap_or(Value::Int(MAX_HASH_VERSION));
        let hash_version = hash_version.as_i64().ok_or_else(|| {
            OdooError::internal(format!("hash_version={hash_version} doesn't exist"))
        })?;
        if hash_version == 1 {
            Ok(Ret::Value(v!(["debit", "credit", "account_id", "partner_id"])))
        } else if (2..=4).contains(&hash_version) {
            Ok(Ret::Value(v!(["name", "debit", "credit", "account_id", "partner_id"])))
        } else {
            Err(OdooError::internal(format!("hash_version={hash_version} doesn't exist")))
        }
    }
}

// ---------------------------------------------------------------------------
// The reconciled-lines lookups (account_move_line.py:3805-3835).
// ---------------------------------------------------------------------------

method! {
    /// `_reconciled_lines()` (account_move_line.py:3805): the ids of the lines
    /// reconciled with the reconciled lines of `self`.
    pub async fn _reconciled_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut ids: Vec<Value> = Vec::new();
        let reconciled = recs.filtered_field("reconciled").await?;
        for aml in reconciled.iter() {
            let credit = val_f64(&aml.get("credit").await?, "aml.credit")?;
            let matched = if credit > 0.0 {
                aml.recs("matched_debit_ids").await?
            } else {
                aml.recs("matched_credit_ids").await?
            };
            for partial in matched.iter() {
                let move_id = if credit > 0.0 {
                    partial.recs("debit_move_id").await?
                } else {
                    partial.recs("credit_move_id").await?
                };
                if let Some(id) = move_id.ids().first() {
                    ids.push(id.to_value());
                }
            }
            if let Some(id) = aml.ids().first() {
                ids.push(id.to_value());
            }
        }
        Ok(Ret::Value(Value::from_vec(ids)))
    }
}

method! {
    /// `_reconciled_by_number()` (account_move_line.py:3812): the mapping of
    /// all the lines matched with the lines in self grouped by matching number.
    /// The dict keyed by the matching numbers in Python travels as an object
    /// whose entries are the id arrays of the lines (a recordset cannot travel,
    /// contract §14); the falsy numbers are skipped, as no caller looks them
    /// up.
    pub async fn _reconciled_by_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(reconciled_by_number_impl(recs).await?))
    }
}

/// The body of `_reconciled_by_number` (account_move_line.py:3812): an object
/// keyed by the matching numbers, the values being the id arrays of the
/// matched lines.
pub(crate) async fn reconciled_by_number_impl(recs: &Records) -> OdooResult<Value> {
    // matching_numbers = [n for n in set(self.mapped('matching_number')) if n]
    let mut matching_numbers: Vec<String> = Vec::new();
    for value in recs.mapped("matching_number").await? {
        if let Some(number) = value.as_str() {
            if !matching_numbers.iter().any(|seen| seen == number) {
                matching_numbers.push(number.to_string());
            }
        }
    }
    if matching_numbers.is_empty() {
        return Ok(v!({}));
    }
    let numbers = Value::from_vec(matching_numbers.iter().map(|number| Value::from(number.as_str())));
    let rows = recs
        .sudo(true)
        ._read_group(
            &v!([v!(["matching_number", "in", numbers])]),
            &["matching_number".to_string()],
            &["id:recordset".to_string()],
            &[],
            0,
            None,
            None,
        )
        .await?;
    let mut mapping = Object::new();
    for row in rows {
        let Value::Tuple(cells) = &row else {
            return Err(OdooError::internal("_read_group did not return tuples"));
        };
        let number = cells.first().cloned().ok_or_else(|| OdooError::internal("empty _read_group row"))?;
        let lines = cells.get(1).cloned().ok_or_else(|| OdooError::internal("empty _read_group row"))?;
        // Python: `lines.with_env(self.env)` — the read is sudo, the values
        // are plain ids browsed in the caller's environment
        if number.is_truthy() {
            mapping.insert(number.to_string(), lines);
        }
    }
    Ok(Value::Object(mapping))
}

method! {
    /// `_filter_reconciled_by_number(mapping)` (account_move_line.py:3823):
    /// all the lines matched with the lines in self, using a mapping built
    /// with `_reconciled_by_number` to avoid multiple calls to the database.
    /// The mapping travels as the object of `_reconciled_by_number`.
    pub async fn _filter_reconciled_by_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mapping: Value = p.get("mapping", Value::Null)?;
        p.done()?;
        Ok(Ret::Records(filter_reconciled_by_number_impl(recs, &mapping).await?))
    }
}

/// The body of `_filter_reconciled_by_number` (account_move_line.py:3823).
/// `mapping` is the object of `_reconciled_by_number` (number -> id arrays).
pub(crate) async fn filter_reconciled_by_number_impl(recs: &Records, mapping: &Value) -> OdooResult<Records> {
    // We ignore Import matching numbers as they are not truly reconciled yet
    let mut matching_numbers: Vec<String> = Vec::new();
    for value in recs.mapped("matching_number").await? {
        if let Some(number) = value.as_str() {
            if !number.starts_with('I') && !matching_numbers.iter().any(|seen| seen == number) {
                matching_numbers.push(number.to_string());
            }
        }
    }
    let mut matched_ids: Vec<Id> = Vec::new();
    for number in &matching_numbers {
        let lines = mapping
            .as_object()
            .and_then(|mapping| mapping.get(number))
            .ok_or_else(|| OdooError::internal(format!("KeyError: {number:?}")))?;
        matched_ids.extend(ids_of_value(lines));
    }
    Ok(recs.union_one(&recs.browse(matched_ids))?)
}

method! {
    /// `_all_reconciled_lines()` (account_move_line.py:3833): all the lines
    /// matched with the lines in self.
    pub async fn _all_reconciled_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mapping = reconciled_by_number_impl(recs).await?;
        Ok(Ret::Records(filter_reconciled_by_number_impl(recs, &mapping).await?))
    }
}

// ---------------------------------------------------------------------------
// The attachment lookups (account_move_line.py:3837-3855).
// ---------------------------------------------------------------------------

method! {
    /// `_get_attachment_domains()` (account_move_line.py:3837): the domains of
    /// the attachments of the business documents behind the lines.
    pub async fn _get_attachment_domains(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let move_id = recs.recs("move_id").await?;
        let mut domains = vec![v!([
            v!(["res_model", "=", "account.move"]),
            v!(["res_id", "in", ids_list_value(&move_id)]),
            v!(["res_field", "in", v!([Value::Bool(false), v!("invoice_pdf_report_file")])]),
        ])];
        let statement_id = recs.recs("statement_id").await?;
        if !statement_id.is_empty() {
            domains.push(v!([
                v!(["res_model", "=", "account.bank.statement"]),
                v!(["res_id", "in", ids_list_value(&statement_id)]),
            ]));
        }
        let payment_id = recs.recs("payment_id").await?;
        if !payment_id.is_empty() {
            domains.push(v!([
                v!(["res_model", "=", "account.payment"]),
                v!(["res_id", "in", ids_list_value(&payment_id)]),
            ]));
        }
        Ok(Ret::Value(Value::from_vec(domains)))
    }
}

method! {
    /// `_get_attachment_by_record(id_model2attachments, move_line)` —
    /// `@api.model` (account_move_line.py:3850). The mapping is keyed by
    /// `(model, id)` tuples in Python; a dynamic call carries an object whose
    /// keys are the `"<model>,<id>"` strings (`"False"` for an unset id — see
    /// the status file). `None` is returned when no entry matches.
    pub async fn _get_attachment_by_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let id_model2attachments: Value = p.get("id_model2attachments", Value::Null)?;
        let move_line_value: Value = p.get("move_line", Value::Null)?;
        p.done()?;
        let mapping = id_model2attachments.as_object().cloned().unwrap_or_default();
        let move_line = recs_of_value(&move_line_value, recs);
        // the id part of a `"<model>,<id>"` key: the id of the m2o, "False"
        // when it is unset
        let id_part = |recs: &Records| -> String {
            match recs.ids().first() {
                Some(Id::Db(id)) => id.to_string(),
                _ => "False".to_string(),
            }
        };
        let lookup = |model: &str, id_part: &str| -> Option<Value> {
            mapping
                .get(&format!("{model},{id_part}"))
                .filter(|value| value.is_truthy())
                .cloned()
        };
        let move_id_part = id_part(&move_line.recs("move_id").await?);
        let statement_id_part = id_part(&move_line.recs("statement_id").await?);
        let payment_id_part = id_part(&move_line.recs("payment_id").await?);
        let found = lookup("account.move", &move_id_part)
            .or_else(|| lookup("account.bank.statement", &statement_id_part))
            .or_else(|| lookup("account.payment", &payment_id_part));
        Ok(Ret::from(found))
    }
}

// ---------------------------------------------------------------------------
// `_get_tax_exigible_domain` (account_move_line.py:3858) — `@api.model`.
// ---------------------------------------------------------------------------

method! {
    /// `_get_tax_exigible_domain()` — `@api.model` (account_move_line.py:3858):
    /// a domain to be used to identify the move lines that are allowed to be
    /// taken into account in the tax report. The domain is returned in its
    /// legacy list form (the shape a search method returns).
    pub async fn _get_tax_exigible_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        let cond = |field: &'static str, operator: &'static str, value: Value| {
            Domain::condition(field, operator, CondValue::Value(value))
        };
        // Lines from non-CABA taxes are always exigible: exigible if at least
        // one tax from tax_ids isn't on_payment
        let non_caba = cond("tax_line_id.tax_exigibility", "!=", v!("on_payment"))
            .or_(cond("tax_ids.tax_exigibility", "!=", v!("on_payment")));
        // Lines from CABA entries are always exigible
        let caba = cond("move_id.tax_cash_basis_rec_id", "!=", Value::Bool(false)).or_(non_caba);
        // Lines with only tags are always exigible
        let tags_only = cond("tax_line_id", "=", Value::Bool(false))
            .and_(cond("tax_ids", "=", Value::Bool(false)));
        // Lines on moves without any payable or receivable line are always exigible
        let domain = cond("move_id.always_tax_exigible", "=", Value::Bool(true)).or_(tags_only).or_(caba);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

// ---------------------------------------------------------------------------
// The product helpers (account_move_line.py:3877-3902).
// ---------------------------------------------------------------------------

method! {
    /// `_get_invoiced_qty_per_product()` (account_move_line.py:3877): the
    /// invoiced quantity of each product, signed by the move type. The dict
    /// keyed by product recordsets in Python travels as an object keyed by the
    /// product id strings (see the status file).
    pub async fn _get_invoiced_qty_per_product(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut qties: Vec<(String, f64)> = Vec::new(); // a defaultdict(float), insertion order kept
        for aml in recs.iter() {
            let quantity = val_f64(&aml.get("quantity").await?, "aml.quantity")?;
            let product_uom_id = aml.recs("product_uom_id").await?;
            let uom_id = aml.recs("product_id").await?.recs("uom_id").await?;
            let ret = product_uom_id
                .call("_compute_quantity", &[Value::from(quantity), ids_value(&uom_id)], &Object::new())
                .await?;
            let qty = call_value(ret, "uom._compute_quantity")?
                .to_f64()
                .ok_or_else(|| OdooError::internal("uom._compute_quantity did not return a number"))?;
            let move_type = aml.recs("move_id").await?.get("move_type").await?;
            let product = aml.recs("product_id").await?;
            let key = record_key(&product);
            let entry = match qties.iter_mut().find(|(seen, _)| *seen == key) {
                Some((_, value)) => value,
                None => {
                    qties.push((key.clone(), 0.0));
                    &mut qties.last_mut().expect("just pushed").1
                }
            };
            if move_type == v!("out_invoice") {
                *entry += qty;
            } else if move_type == v!("out_refund") {
                *entry -= qty;
            }
        }
        let mut result = Object::new();
        for (key, value) in qties {
            result.insert(key, Value::from(value));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_cogs_value()` (account_move_line.py:3887): the COGS price unit in
    /// the product's default unit of measure.
    pub async fn _get_cogs_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(recs.recs("product_id").await?.get("standard_price").await?))
    }
}

method! {
    /// `_use_inventory_valuation()` (account_move_line.py:3893): whether this
    /// line's product is valued in real time in the stock valuation account:
    /// used to redirect a purchase line to that account, and to decide whether
    /// a sale/purchase line should get a COGS/price-difference entry at all.
    /// Overridden by `stock_account` to exclude dropshipped (or, via `repair`,
    /// already-accounted) lines, which never touch stock.
    pub async fn _use_inventory_valuation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let product_id = recs.recs("product_id").await?;
        if product_id.get("valuation").await? != v!("real_time") {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        Ok(Ret::Value(Value::Bool(product_id.get("is_storable").await?.is_truthy())))
    }
}

// ---------------------------------------------------------------------------
// The lock-date protected fields (account_move_line.py:3904).
// ---------------------------------------------------------------------------

method! {
    /// `_get_lock_date_protected_fields()` (account_move_line.py:3904): the
    /// names of the fields that should be protected by the accounting fiscal
    /// year and tax lock dates.
    pub async fn _get_lock_date_protected_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Object(vals! {
            "tax": v!(["balance", "tax_line_id", "tax_ids", "tax_tag_ids"]),
            "fiscal": v!([
                "balance", "tax_line_id", "tax_ids", "tax_tag_ids",
                "account_id", "journal_id", "amount_currency", "currency_id", "partner_id",
            ]),
            "reconciliation": v!(["account_id", "date", "balance", "amount_currency", "currency_id"]),
        })))
    }
}

// ---------------------------------------------------------------------------
// `get_import_templates` (account_move_line.py:3917) — `@api.model`.
// ---------------------------------------------------------------------------

method! {
    /// `get_import_templates()` — `@api.model` (account_move_line.py:3917).
    pub async fn get_import_templates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from_vec(vec![Value::Object(vals! {
            "label": "Template for Journal Items",
            "template": "/account/static/xls/aml_import_template.xlsx",
        })])))
    }
}

// ---------------------------------------------------------------------------
// `_prepare_edi_vals_to_export` (account_move_line.py:3923).
// ---------------------------------------------------------------------------

method! {
    /// `_prepare_edi_vals_to_export()` (account_move_line.py:3923): the same
    /// purpose as `move._prepare_edi_vals_to_export` but for a single invoice
    /// line. The `'line'` entry carries the ids of `self` (a recordset cannot
    /// travel in a dict value, contract §14).
    pub async fn _prepare_edi_vals_to_export(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let currency = recs.recs("currency_id").await?;
        let price_unit = val_f64(&recs.get("price_unit").await?, "price_unit")?;
        let quantity = val_f64(&recs.get("quantity").await?, "quantity")?;
        let price_subtotal = val_f64(&recs.get("price_subtotal").await?, "price_subtotal")?;
        let price_total = val_f64(&recs.get("price_total").await?, "price_total")?;
        let discount = val_f64(&recs.get("discount").await?, "discount")?;

        // Python: `1 - self.discount / 100.0`
        let unit_after_discount = price_unit * (1.0 - discount / 100.0);
        let gross_price_subtotal = if discount == 100.0 {
            super::helpers::currency_round(&currency, price_unit * quantity).await?
        } else {
            super::helpers::currency_round(&currency, price_subtotal / (1.0 - discount / 100.0)).await?
        };
        let round = |value| super::helpers::currency_round(&currency, value);
        let unece_uom_code = recs
            .recs("product_id")
            .await?
            .recs("product_tmpl_id")
            .await?
            .recs("uom_id")
            .await?
            .call("_get_unece_code", &[], &Object::new())
            .await?;
        Ok(Ret::Value(Value::Object(vals! {
            "line": ids_value(recs),
            "price_unit_after_discount": Value::from(round(unit_after_discount).await?),
            "price_subtotal_before_discount": Value::from(gross_price_subtotal),
            "price_subtotal_unit": if quantity != 0.0 {
                Value::from(round(price_subtotal / quantity).await?)
            } else {
                v!(0.0)
            },
            "price_total_unit": if quantity != 0.0 {
                Value::from(round(price_total / quantity).await?)
            } else {
                v!(0.0)
            },
            "price_discount": Value::from(gross_price_subtotal - price_subtotal),
            "price_discount_unit": if quantity != 0.0 {
                Value::from((gross_price_subtotal - price_subtotal) / quantity)
            } else {
                v!(0.0)
            },
            "gross_price_total_unit": if quantity != 0.0 {
                Value::from(round(gross_price_subtotal / quantity).await?)
            } else {
                v!(0.0)
            },
            "unece_uom_code": call_value(unece_uom_code, "uom._get_unece_code")?,
        })))
    }
}
