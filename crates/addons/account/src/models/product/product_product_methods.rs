//! Port of the `ProductProduct` methods of
//! `odoo/addons/account/models/product.py` lines 343-715 (unit
//! account-mdl-product): the catalog-section search, the unit-price helpers,
//! the tax string and the product-retrieval machinery of the EDI imports.
//! The `ModelDef` description lives in the sibling
//! [`super::product_product`] module.
//!
//! `difflib.SequenceMatcher(None, a, b).ratio()` of the Python stdlib is
//! ported here as [`sequence_matcher_ratio`] (no Rust equivalent exists in
//! the crate's dependencies; `isjunk` is always `None` on the Python call
//! site, and the autojunk purge of `__chain_b` is kept).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method::{Params, Ret};
use odoo_orm::models_recordset::BoxedPredicate;
use odoo_orm::records::Records;
use odoo_tools::constants::IN_MAX;
use odoo_tools::misc::split_every_with;

use super::{
    call_bool, call_object, call_value, id_value, ids_list_value_of, ids_of_value, into_value,
    rec_ids_value, recs_of_value, truthy_opt, value_eq,
};

/// `float(value)`: an internal error where Python would raise `TypeError`.
fn float_of(value: &Value, what: &str) -> OdooResult<f64> {
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not a number")))
}

// ---------------------------------------------------------------------------
// difflib.SequenceMatcher (Python stdlib), as used on product.py:555
// ---------------------------------------------------------------------------

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `SequenceMatcher(None, a, b).ratio()`: twice the total size of the
/// matching blocks divided by the sum of the sequence lengths (1.0 when both
/// are empty). The autojunk purge of `__chain_b` (popular elements of ``b``
/// dropped from the index when `len(b) >= 200`) is ported; `isjunk` is always
/// `None` on the call site, so the junk-incorporating extension loops reduce
/// to their non-junk forms.
pub(crate) fn sequence_matcher_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();

    // __chain_b: the positions of each element of b (isjunk=None: no junk)
    let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
    for (i, &elt) in b.iter().enumerate() {
        b2j.entry(elt).or_default().push(i);
    }
    // Purge popular elements that are not junk (autojunk, len(b) >= 200)
    let n = b.len();
    if n >= 200 {
        let ntest = n / 100 + 1;
        let popular: Vec<char> =
            b2j.iter().filter(|(_, idxs)| idxs.len() > ntest).map(|(elt, _)| *elt).collect();
        for elt in popular {
            b2j.remove(&elt);
        }
    }

    /// `find_longest_match(alo, ahi, blo, bhi)`: `(i, j, k)` such that
    /// `a[i:i+k] == b[j:j+k]`, of the maximal blocks the one starting
    /// earliest in a, then in b.
    fn find_longest_match(
        a: &[char],
        b: &[char],
        b2j: &HashMap<char, Vec<usize>>,
        alo: usize,
        ahi: usize,
        blo: usize,
        bhi: usize,
    ) -> (usize, usize, usize) {
        let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0);
        // during an iteration of the loop, j2len[j] = length of longest
        // match ending with a[i-1] and b[j]
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut newj2len: HashMap<usize, usize> = HashMap::new();
            if let Some(js) = b2j.get(&a[i]) {
                for &j in js {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    // k = j2len.get(j-1, 0) + 1 (j-1 == -1 reads as 0)
                    let k = j2len.get(&j.wrapping_sub(1)).copied().unwrap_or(0) + 1;
                    if k > bestsize {
                        besti = i + 1 - k;
                        bestj = j + 1 - k;
                        bestsize = k;
                    }
                    newj2len.insert(j, k);
                }
            }
            j2len = newj2len;
        }
        // Extend the best by non-junk elements on each end. In particular,
        // "popular" non-junk elements aren't in b2j, which greatly speeds
        // the inner loop above, but also means "the best" match so far
        // doesn't contain any junk *or* popular non-junk elements.
        while besti > alo && bestj > blo && a[besti - 1] == b[bestj - 1] {
            besti -= 1;
            bestj -= 1;
            bestsize += 1;
        }
        while besti + bestsize < ahi && bestj + bestsize < bhi && a[besti + bestsize] == b[bestj + bestsize] {
            bestsize += 1;
        }
        // (with isjunk=None the junk-incorporating loops of the Python
        // version never extend anything)
        (besti, bestj, bestsize)
    }

    // get_matching_blocks: the explicit queue of the current Python, sorted
    // at the end, then the adjacent equal blocks collapsed
    let mut queue: Vec<(usize, usize, usize, usize)> = vec![(0, a.len(), 0, b.len())];
    let mut matching_blocks: Vec<(usize, usize, usize)> = Vec::new();
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = find_longest_match(&a, &b, &b2j, alo, ahi, blo, bhi);
        if k > 0 {
            matching_blocks.push((i, j, k));
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    matching_blocks.sort_unstable();

    let mut matches = 0usize;
    let (mut i1, mut j1, mut k1) = (0usize, 0usize, 0usize);
    for (i2, j2, k2) in matching_blocks {
        if i1 + k1 == i2 && j1 + k1 == j2 {
            k1 += k2;
        } else {
            if k1 > 0 {
                matches += k1;
            }
            i1 = i2;
            j1 = j2;
            k1 = k2;
        }
    }
    if k1 > 0 {
        matches += k1;
    }
    // _calculate_ratio
    let length = a.len() + b.len();
    if length > 0 {
        2.0 * matches as f64 / length as f64
    } else {
        1.0
    }
}

// ---------------------------------------------------------------------------
// Catalog section search (product.py:343-357)
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_search_is_in_selected_catalog_section(self, operator, value)`
    /// (product.py:343): the ids of the products sitting in the catalog
    /// section of the context.
    pub async fn _search_is_in_selected_catalog_section(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        // (the value argument is accepted but not used, as in Python)
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" {
            // Python: `return NotImplemented` — the search machinery raises
            // when a search helper returns it.
            return Err(OdooError::internal(format!(
                "Invalid operator {operator} for _search_is_in_selected_catalog_section"
            )));
        }
        let ctx = recs.env().context();
        let order_id = ctx.get("order_id").cloned().unwrap_or(Value::Bool(false));
        let order_model = ctx.get("product_catalog_order_model").and_then(Value::as_str).map(str::to_string);
        let line_field = ctx.get("child_field").and_then(Value::as_str).map(str::to_string);
        if !order_id.is_truthy() || order_model.is_none() || line_field.is_none() {
            return Ok(Ret::Value(Value::Array(vec![])));
        }
        let order_lines = recs
            .model(order_model.as_deref().unwrap_or_default())
            .browse(ids_of_value(&order_id))
            .recs(line_field.as_deref().unwrap_or_default())
            .await?;
        let in_section = order_lines
            .filtered(|line| {
                Box::pin(async move { Ok(call_bool(line, "_is_in_section", &[], &Object::new()).await?) })
                    as BoxedPredicate<'_>
            })
            .await?;
        let product_ids = in_section.mapped_recs("product_id").await?;
        let triple = Value::from_vec(vec![v!("id"), v!("in"), Value::from_vec(ids_list_value_of(&product_ids))]);
        Ok(Ret::Value(Value::from_vec(vec![triple])))
    }
}

odoo_orm::method! {
    /// `_get_product_accounts(self)` (product.py:359): the accounts of the
    /// product template.
    pub async fn _get_product_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let template = recs.mapped_recs("product_tmpl_id").await?;
        let accounts = call_object(&template, "_get_product_accounts", &[], &Object::new()).await?;
        Ok(Ret::Value(Value::Object(accounts)))
    }
}

// ---------------------------------------------------------------------------
// Unit price helpers (product.py:362-447)
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_tax_included_unit_price(self, company, currency, document_date,
    /// document_type, is_refund_document=False, product_uom=None,
    /// product_currency=None, product_price_unit=None, product_taxes=None,
    /// fiscal_position=None, document_tax_mode=None)` (product.py:362).
    /// Helper to get the price unit from different models. This is needed to
    /// compute the same unit price in different models (sale order, account
    /// move, etc.) with same parameters.
    pub async fn _get_tax_included_unit_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company: Value = p.get("company", Value::Null)?;
        let currency: Value = p.get("currency", Value::Null)?;
        let document_date: Value = p.get("document_date", Value::Null)?;
        let document_type: Value = p.get("document_type", Value::Null)?;
        let is_refund_document: bool = p.get("is_refund_document", false)?;
        let product_uom: Option<Value> = p.opt("product_uom")?;
        let product_currency: Option<Value> = p.opt("product_currency")?;
        let product_price_unit: Option<Value> = p.opt("product_price_unit")?;
        let product_taxes: Option<Value> = p.opt("product_taxes")?;
        let fiscal_position: Option<Value> = p.opt("fiscal_position")?;
        let document_tax_mode: Option<Value> = p.opt("document_tax_mode")?;
        p.done()?;
        // (unused in this method, kept in the signature for the overrides)
        let _ = is_refund_document;
        recs.ensure_one()?;
        let company_recs = recs_of_value(&company, &recs.model("res.company"));
        company_recs.ensure_one()?;

        let product = recs;

        if !document_type.is_truthy() {
            // Python: `assert document_type`
            return Err(OdooError::internal("assert document_type"));
        }

        let product_uom = match product_uom {
            Some(uom) => recs_of_value(&uom, &recs.model("uom.uom")),
            None => product.recs("uom_id").await?,
        };
        let product_currency_recs = match product_currency {
            Some(currency_value) if currency_value.is_truthy() => {
                recs_of_value(&currency_value, &recs.model("res.currency"))
            }
            _ => {
                if value_eq(&document_type, &v!("sale")) {
                    product.recs("currency_id").await?
                } else if value_eq(&document_type, &v!("purchase")) {
                    company_recs.recs("currency_id").await?
                } else {
                    recs.model("res.currency")
                }
            }
        };
        let product_price_unit = match product_price_unit {
            Some(price) => price,
            None => {
                if value_eq(&document_type, &v!("sale")) {
                    product.with_company(&company_recs).await?.get("lst_price").await?
                } else if value_eq(&document_type, &v!("purchase")) {
                    product.with_company(&company_recs).await?.get("standard_price").await?
                } else {
                    return Ok(Ret::Value(v!(0.0)));
                }
            }
        };
        let mut product_taxes = match product_taxes {
            Some(taxes) => recs_of_value(&taxes, &recs.model("account.tax")),
            None => {
                if value_eq(&document_type, &v!("sale")) {
                    product.recs("taxes_id").await?
                } else if value_eq(&document_type, &v!("purchase")) {
                    product.recs("supplier_taxes_id").await?
                } else {
                    recs.model("account.tax")
                }
            }
        };
        if !product_taxes.is_empty() {
            product_taxes = into_taxes(
                product_taxes.call("_filter_taxes_by_company", &[rec_ids_value(&company_recs)?], &Object::new())
                    .await?,
                &product_taxes,
            )?;
        }
        // Apply unit of measure.
        let own_uom = product.recs("uom_id").await?;
        let mut product_price_unit = product_price_unit;
        if !product_uom.is_empty() && own_uom != product_uom {
            product_price_unit = call_value(
                &own_uom,
                "_compute_price",
                &[product_price_unit, rec_ids_value(&product_uom)?],
                &Object::new(),
            )
            .await?;
        }

        // Apply document tax mode.
        if document_tax_mode.as_ref().map(Value::is_truthy).unwrap_or(false) {
            product_price_unit = call_value(
                product,
                "_adapt_price_unit_to_document_tax_mode",
                &[
                    product_price_unit,
                    rec_ids_value(&product_taxes)?,
                    rec_ids_value(&product_uom)?,
                    document_tax_mode.clone().unwrap_or(Value::Null),
                ],
                &Object::new(),
            )
            .await?;
        }

        // Apply fiscal position.
        let fiscal_position = fiscal_position.filter(|v| v.is_truthy());
        if !product_taxes.is_empty() && fiscal_position.is_some() {
            product_price_unit = call_value(
                product,
                "_get_tax_included_unit_price_from_price",
                &[product_price_unit],
                &vals! {
                    "fiscal_position": fiscal_position.clone().unwrap_or(Value::Null),
                    "document_tax_mode": document_tax_mode.clone().unwrap_or(Value::Null),
                },
            )
            .await?;
        }

        // Apply currency rate.
        let currency_recs = recs_of_value(&currency, &recs.model("res.currency"));
        if currency_recs != product_currency_recs {
            product_price_unit = call_value(
                &product_currency_recs,
                "_convert",
                &[
                    product_price_unit,
                    rec_ids_value(&currency_recs)?,
                    rec_ids_value(&company_recs)?,
                    document_date,
                ],
                &vals! {"round": false},
            )
            .await?;
        }

        Ok(Ret::Value(product_price_unit))
    }
}

/// The `account.tax` recordset a dynamic-call result stands for.
fn into_taxes(ret: Ret, taxes: &Records) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        _ => Ok(recs_of_value(&into_value(ret), taxes)),
    }
}

odoo_orm::method! {
    /// `_get_tax_included_unit_price_from_price(self, product_price_unit,
    /// product_taxes, fiscal_position=None, product_taxes_after_fp=None,
    /// document_tax_mode=None)` (product.py:426).
    pub async fn _get_tax_included_unit_price_from_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_price_unit: Value = p.get("product_price_unit", Value::Null)?;
        let product_taxes: Value = p.get("product_taxes", Value::Null)?;
        let fiscal_position: Option<Value> = p.opt("fiscal_position")?;
        let product_taxes_after_fp: Option<Value> = p.opt("product_taxes_after_fp")?;
        let document_tax_mode: Option<Value> = p.opt("document_tax_mode")?;
        p.done()?;
        let taxes = recs_of_value(&product_taxes, &recs.model("account.tax"));
        if taxes.is_empty() {
            return Ok(Ret::Value(product_price_unit));
        }
        let taxes_after_fp = match product_taxes_after_fp {
            Some(after_fp) => Some(after_fp),
            None => match fiscal_position.filter(|v| v.is_truthy()) {
                None => None,
                Some(fiscal_position) => {
                    let fpos = recs_of_value(&fiscal_position, &recs.model("account.fiscal.position"));
                    Some(call_value(&fpos, "map_tax", &[product_taxes.clone()], &Object::new()).await?)
                }
            },
        };
        let Some(taxes_after_fp) = taxes_after_fp else {
            return Ok(Ret::Value(product_price_unit));
        };
        // product_taxes._adapt_price_unit_to_another_taxes(price_unit=...,
        //     product=self, original_taxes=product_taxes,
        //     new_taxes=product_taxes_after_fp, document_tax_mode=document_tax_mode)
        let price_unit = call_value(
            &taxes,
            "_adapt_price_unit_to_another_taxes",
            &[],
            &vals! {
                "price_unit": product_price_unit,
                "product": id_value(recs)?,
                "original_taxes": product_taxes.clone(),
                "new_taxes": taxes_after_fp,
                "document_tax_mode": document_tax_mode.unwrap_or(Value::Null),
            },
        )
        .await?;
        Ok(Ret::Value(price_unit))
    }
}

odoo_orm::method! {
    /// `_compute_tax_string(self)` (product.py:451).
    pub async fn _compute_tax_string(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let price = record.get("lst_price").await?;
            // record.product_tmpl_id._construct_tax_string(record.lst_price)
            let template = record.recs("product_tmpl_id").await?;
            let tax_string = call_value(&template, "_construct_tax_string", &[price], &Object::new()).await?;
            record.set("tax_string", tax_string).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_adapt_price_unit_to_document_tax_mode(self, product_price_unit,
    /// product_taxes, product_uom, document_tax_mode)` (product.py:456,
    /// `@api.model`): undo the document tax mode of the company on the price.
    pub async fn _adapt_price_unit_to_document_tax_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_price_unit: Value = p.get("product_price_unit", Value::Null)?;
        let product_taxes: Value = p.get("product_taxes", Value::Null)?;
        let product_uom: Value = p.get("product_uom", Value::Null)?;
        let document_tax_mode: Value = p.get("document_tax_mode", Value::Null)?;
        p.done()?;
        let price_include = recs.recs("company_id").await?.get("account_price_include").await?;
        if value_eq(&document_tax_mode, &price_include) {
            return Ok(Ret::Value(product_price_unit));
        }
        let taxes = recs_of_value(&product_taxes, &recs.model("account.tax"));
        let results = call_object(
            &taxes,
            "_get_tax_details",
            &[],
            &vals! {
                "price_unit": product_price_unit.clone(),
                "quantity": 1.0,
                "rounding_method": "round_globally",
                "product": id_value(recs)?,
                "product_uom": product_uom.clone(),
                "document_tax_mode": price_include.clone(),
            },
        )
        .await?;
        let mut price_unit;
        if value_eq(&document_tax_mode, &v!("tax_included")) {
            price_unit = results.get("total_included").cloned().unwrap_or(Value::Bool(false));
            let taxes_data = results
                .get("taxes_data")
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            for tax_data in taxes_data {
                let tax_data = tax_data
                    .as_object()
                    .ok_or_else(|| OdooError::internal("_get_tax_details: taxes_data item is not a dict"))?;
                let tax = recs_of_value(
                    tax_data.get("tax").unwrap_or(&Value::Bool(false)),
                    &recs.model("account.tax"),
                );
                let price_include_override = tax.get("price_include_override").await?;
                if value_eq(&price_include_override, &v!("tax_excluded")) {
                    let tax_amount = tax_data.get("tax_amount").cloned().unwrap_or(Value::Bool(false));
                    let (base, amount) = (float_of(&price_unit, "total_included")?, float_of(&tax_amount, "tax_amount")?);
                    price_unit = Value::from(base - amount);
                }
            }
        } else {
            price_unit = results.get("total_excluded").cloned().unwrap_or(Value::Bool(false));
            let taxes_data = results
                .get("taxes_data")
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            for tax_data in taxes_data {
                let tax_data = tax_data
                    .as_object()
                    .ok_or_else(|| OdooError::internal("_get_tax_details: taxes_data item is not a dict"))?;
                let tax = recs_of_value(
                    tax_data.get("tax").unwrap_or(&Value::Bool(false)),
                    &recs.model("account.tax"),
                );
                let price_include_override = tax.get("price_include_override").await?;
                if value_eq(&price_include_override, &v!("tax_included")) {
                    let tax_amount = tax_data.get("tax_amount").cloned().unwrap_or(Value::Bool(false));
                    let (base, amount) = (float_of(&price_unit, "total_excluded")?, float_of(&tax_amount, "tax_amount")?);
                    price_unit = Value::from(base + amount);
                }
            }
        }
        Ok(Ret::Value(price_unit))
    }
}

// ---------------------------------------------------------------------------
// EDI: product retrieval (product.py:486-668)
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_import_retrieve_product_from_barcode(self, product_values)`
    /// (product.py:490).
    pub async fn _import_retrieve_product_from_barcode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_values: Object = p.get("product_values", Object::new())?;
        p.done()?;
        if let Some(barcode) = product_values.get("barcode").filter(|v| v.is_truthy()) {
            return Ok(Ret::Value(v!(
                {"criteria": v!([v!({"domain": v!([v!(["barcode", "=", barcode.clone()])])})])}
            )));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_import_retrieve_product_from_default_code(self, product_values)`
    /// (product.py:495).
    pub async fn _import_retrieve_product_from_default_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_values: Object = p.get("product_values", Object::new())?;
        p.done()?;
        if let Some(default_code) = product_values.get("default_code").filter(|v| v.is_truthy()) {
            return Ok(Ret::Value(v!(
                {"criteria": v!([v!({"domain": v!([v!(["default_code", "=", default_code.clone()])])})])}
            )));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_import_retrieve_product_from_supplierinfo(self, product_values)`
    /// (product.py:500).
    pub async fn _import_retrieve_product_from_supplierinfo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_values: Object = p.get("product_values", Object::new())?;
        p.done()?;
        let vendor_partner_id = product_values.get("vendor_partner_id").cloned().unwrap_or(Value::Bool(false));
        if !vendor_partner_id.is_truthy() {
            return Ok(Ret::Value(v!({})));
        }
        let mut product_codes: Vec<Value> = Vec::new();
        for key in ["sellers_item_id", "standard_item_id", "buyers_item_id"] {
            if let Some(code) = product_values.get(key).filter(|v| v.is_truthy()) {
                product_codes.push(code.clone());
            }
        }
        if product_codes.is_empty() {
            return Ok(Ret::Value(v!({})));
        }
        let domain = v!([
            v!(["product_tmpl_id.seller_ids", "any", v!([
                v!(["partner_id", "=", vendor_partner_id.clone()]),
                v!(["product_code", "in", product_codes]),
            ])]),
        ]);
        Ok(Ret::Value(v!({"criteria": v!([v!({"domain": domain})])})))
    }
}

odoo_orm::method! {
    /// `_import_retrieve_product_from_name(self, product_values)`
    /// (product.py:526): the exact-name criterion, plus the similarity
    /// search as the `search_method` criterion. The nested
    /// `find_product_by_name_similarity` of the Python source is registered
    /// as the [`_import_retrieve_product_from_name_similarity`] method — the
    /// dynamic calls carry criteria by name, and the captured `name` of the
    /// closure travels in the criteria dict (see the status file).
    pub async fn _import_retrieve_product_from_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_values: Object = p.get("product_values", Object::new())?;
        p.done()?;
        let mut name = product_values.get("name").cloned().unwrap_or(Value::Bool(false));
        if !name.is_truthy() {
            return Ok(Ret::None);
        }
        if let Some(text) = name.as_str() {
            if text.contains('\n') {
                // cut Sales Description from the name
                name = Value::from(text.split('\n').next().unwrap_or(""));
            }
        }
        if name.is_truthy() {
            // Python: 'cache_key': str([('name', '=', name)]) — the canonical
            // repr of the leaf list
            let cache_key = Value::from_vec(vec![v!("name"), v!("="), name.clone()]).py_repr();
            let criteria = v!([
                v!({"domain": v!([v!(["name", "=", name.clone()])])}),
                v!({
                    "search_method": "_import_retrieve_product_from_name_similarity",
                    "cache_key": cache_key,
                    "name": name,
                }),
            ]);
            return Ok(Ret::Value(v!({"criteria": criteria})));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `find_product_by_name_similarity(values)` (product.py:532), the nested
    /// function of `_import_retrieve_product_from_name`: returns the first
    /// product whose name similarity ratio with the provided name is at
    /// least the configured threshold (90% by default).
    pub async fn _import_retrieve_product_from_name_similarity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        let name = values
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("find_product_by_name_similarity: missing 'name'"))?
            .to_string();
        // Get similarity threshold from system parameter, fallback to 0.9 if
        // missing, invalid, or out of range (0, 1].
        let mut similarity_threshold = 0.9f64;
        let configured = match recs
            .model("ir.config_parameter")
            .sudo(true)
            .call(
                "get_float",
                &[v!("account.product_name_similarity_threshold"), v!(0.9)],
                &Object::new(),
            )
            .await
        {
            Ok(ret) => into_value(ret).to_f64(),
            // Python catches the ValueError of a bad parameter
            Err(OdooError::Internal(_)) => None,
            Err(error) => return Err(error),
        };
        if let Some(parsed) = configured {
            if parsed <= 0.0 || parsed > 1.0 {
                similarity_threshold = 0.9;
            } else {
                similarity_threshold = parsed;
            }
        }

        // all_product_ids = self.search(Domain.AND([[('name', 'ilike', name)],
        //     values['static_domain']])).ids
        let static_domain = values.get("static_domain").cloned().unwrap_or(Value::Bool(false));
        let full_domain = Domain::and_values(&v!([
            v!([v!(["name", "ilike", name.clone()]), static_domain]),
        ]))?;
        let lowered_name = name.to_lowercase();
        let found = recs.search(&Value::from_vec(full_domain.iter_legacy()), 0, None, None).await?;
        let all_product_ids = found.int_ids()?;
        for products in split_every_with(IN_MAX as usize, all_product_ids, |chunk| recs.browse(chunk)) {
            products.fetch(Some(&["product_tmpl_id"])).await?;
            let templates = products.mapped_recs("product_tmpl_id").await?;
            templates.fetch(Some(&["name"])).await?;
            for product in products.iter() {
                let product_name = product.get("name").await?;
                if sequence_matcher_ratio(&lowered_name, &product_name.to_string().to_lowercase())
                    >= similarity_threshold
                {
                    return Ok(Ret::Records(product));
                }
            }
            products.invalidate_recordset(None, true).await?;
            templates.invalidate_recordset(None, true).await?;
        }
        Ok(Ret::Records(recs.model("product.product")))
    }
}

/// The code-classification extra domains of `_import_retrieve_product`
/// (product.py:613-641): `(values key, product field, code model, code field)`.
static CODE_CLASSIFICATIONS: &[(&str, &str, &str, &str)] = &[
    ("intrastat_code", "intrastat_code_id", "account.intrastat.code", "code"),
    ("unspsc_code", "unspsc_code_id", "product.unspsc.code", "code"),
    ("l10n_ro_cpv_code", "cpv_code_id", "l10n_ro.cpv.code", "code"),
    ("cg_item_classification_code", "l10n_hr_kpd_category_id", "l10n_hr.kpd.category", "name"),
];

odoo_orm::method! {
    /// `_import_retrieve_product(self, search_plan, company,
    /// product_values_list)` (product.py:571, `@api.model`): match the
    /// product values against the search plan. The Python method mutates the
    /// dicts of `product_values_list` in place; the port returns the updated
    /// list (see the status file). The bound methods of ``search_plan`` and
    /// the `search_method` of the criteria travel as registered method names.
    pub async fn _import_retrieve_product(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let search_plan: Vec<Value> = p.get("search_plan", Vec::new())?;
        let company: Value = p.get("company", Value::Null)?;
        let product_values_list: Vec<Value> = p.get("product_values_list", Vec::new())?;
        p.done()?;
        let mut cache: HashMap<String, Value> = HashMap::new();

        // static_domain = Domain.OR([
        //     [*self._check_company_domain(company), ('company_id', '!=', False)],
        //     [('company_id', '=', False)],
        // ])
        let check_company_domain = call_value(recs, "_check_company_domain", &[company.clone()], &Object::new()).await?;
        let mut company_owned_leaves = check_company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        company_owned_leaves.push(v!(["company_id", "!=", false]));
        let static_domain = Domain::or_all(vec![
            Domain::new(&Value::from_vec(company_owned_leaves))?,
            Domain::new(&v!([v!(["company_id", "=", false])]))?,
        ]);

        let mut updated_values_list: Vec<Value> = Vec::with_capacity(product_values_list.len());
        for product_values_value in &product_values_list {
            let mut product_values = product_values_value
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("_import_retrieve_product: product_values must be a dict"))?;
            if product_values.get("product").map(Value::is_truthy).unwrap_or(false) {
                updated_values_list.push(Value::Object(product_values));
                continue;
            }
            let mut product: Option<Records> = None;
            for plan in &search_plan {
                // plan: (priority, bound method) — the method travels as its
                // registered name
                let method_name = plan
                    .as_slice()
                    .and_then(|items| items.get(1))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let Some(method_name) = method_name else { continue };
                let plan_values = match truthy_opt(recs.call(&method_name, &[product_values_value.clone()], &Object::new()).await?) {
                    Some(plan_values) => plan_values,
                    None => continue,
                };
                let criteria_list = plan_values
                    .get("criteria")
                    .and_then(Value::as_slice)
                    .map(<[Value]>::to_vec)
                    .unwrap_or_default();
                for criteria_value in criteria_list {
                    let criteria = criteria_value
                        .as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("_import_retrieve_product: criteria must be a dict"))?;
                    let domain_value = criteria.get("domain").cloned();
                    let search_method =
                        criteria.get("search_method").and_then(Value::as_str).map(str::to_string);
                    let cache_key_base = match &domain_value {
                        Some(domain) if domain.is_truthy() => {
                            // Python: `domain = list(domain); cache_key = str(domain)`
                            Some(domain.py_repr())
                        }
                        _ => criteria.get("cache_key").and_then(Value::as_str).map(str::to_string),
                    };
                    // Python: `cache_key = frozendict({...})` — the port keys
                    // the cache by the canonical repr of that dict
                    let cache_key = {
                        let mut key = Object::new();
                        key.insert(
                            "cache_key".to_string(),
                            cache_key_base.clone().map(Value::from).unwrap_or(Value::Null),
                        );
                        for &(values_key, _, _, _) in CODE_CLASSIFICATIONS {
                            key.insert(
                                values_key.to_string(),
                                product_values.get(values_key).cloned().unwrap_or(Value::Bool(false)),
                            );
                        }
                        Value::Object(key).py_repr()
                    };

                    // Look at the cache if the value has already been tested with this key.
                    if let Some(cached) = cache.get(&cache_key) {
                        if cached.is_truthy() {
                            product = Some(recs_of_value(cached, recs));
                            product_values.insert("product".to_string(), cached.clone());
                            break;
                        } else {
                            continue;
                        }
                    }

                    let mut orders: Vec<String> = vec!["company_id".to_string(), "id DESC".to_string()];
                    let mut product_extra_domain: Vec<Value> = Vec::new();
                    for &(values_key, field_name, code_model, code_field) in CODE_CLASSIFICATIONS {
                        let code = product_values.get(values_key).cloned().unwrap_or(Value::Bool(false));
                        if !code.is_truthy() || !recs.contains_field(field_name) {
                            continue;
                        }
                        let code_record = recs
                            .model(code_model)
                            .search(&v!([v!([code_field, "=", code.clone()])]), 0, Some(1), None)
                            .await?;
                        if code_record.is_empty() {
                            continue;
                        }
                        product_extra_domain.push(v!([field_name, "in", v!([id_value(&code_record)?, false])]));
                        orders.insert(1, field_name.to_string());
                    }

                    let product_domain =
                        Domain::and_all(vec![static_domain.clone(), Domain::new(&Value::from_vec(product_extra_domain))?]);

                    let mut found: Option<Records> = None;
                    if let Some(domain) = domain_value.filter(|v| v.is_truthy()) {
                        let full_domain = Domain::and_all(vec![product_domain, Domain::new(&domain)?]);
                        let order = orders.join(", ");
                        found = Some(recs.search(&Value::from_vec(full_domain.iter_legacy()), 0, Some(1), Some(&order)).await?);
                    } else if let Some(search_method) = search_method {
                        // product = search_method({**criteria, 'static_domain': product_domain})
                        let mut values = criteria.clone();
                        values.insert(
                            "static_domain".to_string(),
                            Value::from_vec(product_domain.iter_legacy()),
                        );
                        found = truthy_opt(
                            recs.call(&search_method, &[Value::Object(values)], &Object::new()).await?,
                        )
                        .map(|value| recs_of_value(&value, recs));
                    }

                    if let Some(found) = found.filter(|found| !found.is_empty()) {
                        // Python: `if cache_key:` — the frozendict is always
                        // truthy, the result is always cached
                        cache.insert(cache_key.clone(), rec_ids_value(&found)?);
                        let ids = rec_ids_value(&found)?;
                        product = Some(found);
                        product_values.insert("product".to_string(), ids);
                        break;
                    }
                }
                if product.is_some() {
                    break;
                }
            }
            updated_values_list.push(Value::Object(product_values));
        }
        Ok(Ret::Value(Value::from_vec(updated_values_list)))
    }
}

odoo_orm::method! {
    /// `_get_retrieval_product_search_plan(self)` (product.py:670): the
    /// prioritized retrieval steps. The bound methods of the Python list
    /// travel as the registered method names (see the status file).
    pub async fn _get_retrieval_product_search_plan(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!([
            v!([5, "_import_retrieve_product_from_supplierinfo"]),
            v!([10, "_import_retrieve_product_from_barcode"]),
            v!([15, "_import_retrieve_product_from_default_code"]),
            v!([20, "_import_retrieve_product_from_name"]),
        ])))
    }
}

odoo_orm::method! {
    /// `_retrieve_product(self, company=None, extra_domain=None,
    /// **product_vals)` (product.py:678): search all products and find one
    /// that matches one of the parameters.
    ///
    /// :param name:            The name of the product.
    /// :param default_code:    The default_code of the product.
    /// :param barcode:         The barcode of the product.
    /// :param company:         The company of the product.
    /// :param extra_domain:    Any extra domain to add to the search.
    /// :returns:               A product or an empty recordset if not found.
    pub async fn _retrieve_product(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company: Option<Value> = p.opt("company")?;
        let extra_domain: Option<Value> = p.opt("extra_domain")?;
        let (extra_args, product_vals) = p.remaining();
        if !extra_args.is_empty() {
            return Err(OdooError::internal(format!(
                "got unexpected positional argument(s): {}",
                extra_args.iter().map(Value::py_repr).collect::<Vec<_>>().join(", ")
            )));
        }
        let _ = extra_domain; // accepted but unused by this method, as in Python
        // search_plan=[method[1] for method in sorted(self._get_retrieval_product_search_plan())]
        let plan_value = call_value(recs, "_get_retrieval_product_search_plan", &[], &Object::new()).await?;
        let mut plan: Vec<(i64, String)> = plan_value
            .as_slice()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let parts = item.as_slice()?;
                        Some((parts.first()?.as_i64()?, parts.get(1)?.as_str()?.to_string()))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        plan.sort_by_key(|(priority, _)| *priority);
        let company = match company.filter(|v| v.is_truthy()) {
            Some(company) => company,
            None => rec_ids_value(&recs.env().company().await?)?,
        };
        let updated = call_value(
            recs,
            "_import_retrieve_product",
            &[],
            &vals! {
                "search_plan": Value::from_vec(
                    plan.iter().map(|(priority, name)| v!([*priority, name])).collect::<Vec<_>>(),
                ),
                "company": company,
                "product_values_list": v!([Value::Object(product_vals)]),
            },
        )
        .await?;
        // return product_vals.get('product') or self.env['product.product']
        let product = updated
            .as_slice()
            .and_then(|items| items.first())
            .and_then(|item| item.as_object())
            .and_then(|item| item.get("product"))
            .cloned()
            .unwrap_or(Value::Bool(false));
        let products = recs.model("product.product");
        if product.is_truthy() {
            return Ok(Ret::Records(recs_of_value(&product, &products)));
        }
        Ok(Ret::Records(products))
    }
}

odoo_orm::method! {
    /// `_get_product_domain_search_order(self, **vals)` (product.py:695):
    /// gives the order of search for a product given the parameters.
    ///
    /// :param name:            The name of the product.
    /// :param default_code:    The default_code of the product.
    /// :param barcode:         The barcode of the product.
    /// :returns:               An ordered list of product domains and their
    ///                         associated priority, as `(priority, domain)`
    ///                         tuples (the domain in its legacy list form).
    pub async fn _get_product_domain_search_order(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (extra_args, vals) = p.remaining();
        if !extra_args.is_empty() {
            return Err(OdooError::internal(format!(
                "got unexpected positional argument(s): {}",
                extra_args.iter().map(Value::py_repr).collect::<Vec<_>>().join(", ")
            )));
        }
        let mut sorted_domains: Vec<Value> = Vec::new();
        if let Some(barcode) = vals.get("barcode").filter(|v| v.is_truthy()) {
            let domain = Domain::leaf(&v!("barcode"), &v!("="), barcode)?;
            sorted_domains.push(Value::from((5i64, Value::from_vec(domain.iter_legacy()))));
        }
        if let Some(default_code) = vals.get("default_code").filter(|v| v.is_truthy()) {
            let domain = Domain::leaf(&v!("default_code"), &v!("="), default_code)?;
            sorted_domains.push(Value::from((10i64, Value::from_vec(domain.iter_legacy()))));
        }
        if let Some(name) = vals.get("name").filter(|v| v.is_truthy()) {
            let name = name
                .as_str()
                .ok_or_else(|| OdooError::internal("the 'name' of the product values must be a string"))?
                .split('\n')
                .next()
                .unwrap_or("") // Cut sales description from the name
                .to_string();
            let domain = Domain::leaf(&v!("name"), &v!("=ilike"), &Value::from(name))?;
            sorted_domains.push(Value::from((15i64, Value::from_vec(domain.iter_legacy()))));
        }
        Ok(Ret::Value(Value::from_vec(sorted_domains)))
    }
}

odoo_orm::method! {
    /// `_get_price_diff_account(self)` (product.py:714): the price difference
    /// account of the product template.
    pub async fn _get_price_diff_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let template = recs.mapped_recs("product_tmpl_id").await?;
        // return self.product_tmpl_id._get_price_diff_account()
        template.call("_get_price_diff_account", &[], &Object::new()).await
    }
}

// ---------------------------------------------------------------------------
// Tests: the stdlib port and the pure helpers of the retrieval plan
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // -- sequence_matcher_ratio: the values of the Python difflib ----------

    fn ratio(a: &str, b: &str) -> f64 {
        sequence_matcher_ratio(a, b)
    }

    #[test]
    fn test_sequence_matcher_ratio_known_values() {
        // SequenceMatcher(None, "abcdef", "abXcdef").ratio() = 12/13
        assert!((ratio("abcdef", "abXcdef") - 12.0 / 13.0).abs() < 1e-12);
        // SequenceMatcher(None, "abcde", "fabcd").ratio() = 0.8
        assert!((ratio("abcde", "fabcd") - 0.8).abs() < 1e-12);
        // identical strings
        assert_eq!(ratio("hello world", "hello world"), 1.0);
        // no common character
        assert_eq!(ratio("abc", "xyz"), 0.0);
        // both empty: _calculate_ratio(None-length) = 1.0
        assert_eq!(ratio("", ""), 1.0);
        // one empty
        assert_eq!(ratio("", "abc"), 0.0);
        assert_eq!(ratio("abc", ""), 0.0);
        // the classic docstring example of get_matching_blocks
        // SequenceMatcher(None, "abxcd", "abcd"): blocks (0,0,2) and (3,2,2)
        // -> matches 4, ratio 2*4/9
        assert!((ratio("abxcd", "abcd") - 8.0 / 9.0).abs() < 1e-12);
        // the find_longest_match docstring example
        // SequenceMatcher(None, " abcd", "abcd abcd"): the whole of a matches
        // b[4:9] -> single block (0, 4, 5), matches 5, ratio 2*5/14
        assert!((ratio(" abcd", "abcd abcd") - 5.0 / 7.0).abs() < 1e-12);
    }

    #[test]
    fn test_sequence_matcher_ratio_symmetric_and_ordered() {
        // ratio is symmetric in a and b (verified with the Python stdlib)
        assert!((ratio("kitten", "sitting") - ratio("sitting", "kitten")).abs() < 1e-12);
        // a common prefix only: "prefix_test" vs "prefix_test2" -> 2*11/23
        assert!((ratio("prefix_test", "prefix_test2") - 22.0 / 23.0).abs() < 1e-12);
        // the 90% threshold of the caller: the caller lowercases both sides
        // before comparing (`product.name.lower()`), so equal names pass and
        // distant ones don't
        assert!(ratio("office desk", "office desk") >= 0.9);
        assert!(ratio("office desk", "completely different thing") < 0.9);
    }

    #[test]
    fn test_sequence_matcher_ratio_autojunk_purge_is_neutral_for_identical() {
        // autojunk (len(b) >= 200) removes the popular elements from the
        // index; identical strings still match completely through the
        // extension loop
        let long = "ab".repeat(120);
        assert_eq!(ratio(&long, &long), 1.0);
        // near-identical pair, the value of the Python interpreter: the index
        // only holds the one non-popular element, so the single matching
        // block is (0, 0, 100) — the tail is not re-matched after the purge
        let mut other = long.clone();
        other.replace_range(100..101, "x");
        assert!((ratio(&long, &other) - 200.0 / 480.0).abs() < 1e-9);
    }
}
