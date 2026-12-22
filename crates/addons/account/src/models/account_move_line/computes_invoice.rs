//! The invoice computes of `AccountMoveLine`
//! (`odoo/addons/account/models/account_move_line.py` lines 1222-1462): the
//! unit of measure, quantity, sequence, totals, unit price, taxes, discount
//! allocation and early-payment discount key.

use std::collections::HashMap;

use odoo::prelude::*;

use odoo_orm::domains::Domain;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{
    call_recs, call_value, ids_of_value, is_purchase_document, is_sale_document, m2o_id_value,
    origin_id_of, rec_ids_value,
};

/// The value of a dynamic call that may carry an updated dict: `Ret::None`
/// keeps the previous value (Python mutates the dict in place; the port
/// carries it back through the return value — see the status file).
fn call_value_or(ret: Ret, fallback: Value) -> Value {
    match ret {
        Ret::Value(value) => value,
        _ => fallback,
    }
}

/// A hash key standing for a `Value` (Python dicts are keyed by tuples of
/// recordsets and frozendicts; `Value` is not `Hash`, the port hashes its
/// JSON form).
fn value_key(value: &Value) -> String {
    value.to_json().to_string()
}

// ---------------------------------------------------------------------------
// UOM / QUANTITY / SEQUENCE (account_move_line.py:1222-1253).
// ---------------------------------------------------------------------------

method! {
    /// `_compute_allowed_uom_ids(self)` (account_move_line.py:1223),
    /// `@api.depends('product_id', 'product_id.uom_id', 'product_id.uom_ids',
    ///  'product_id.extra_uom_ids')`.
    pub async fn _compute_allowed_uom_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let available_uoms = call_recs(
                line.recs("product_id")
                    .await?
                    .call("_get_available_uoms", &[], &Object::new())
                    .await?,
                &recs.model("uom.uom"),
            );
            line.set("allowed_uom_ids", rec_ids_value(&available_uoms)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_uom_id(self)` (account_move_line.py:1228),
    /// `@api.depends('product_id')`.
    pub async fn _compute_product_uom_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs
            .filtered(|l| {
                Box::pin(async move { Ok(l.get("parent_state").await? == v!("draft")) })
            })
            .await?
            .iter()
        {
            // vendor bills should have the product purchase UOM
            if is_purchase_document(&line.recs("move_id").await?, false).await? {
                let product = line.recs("product_id").await?;
                let seller_ids = call_recs(
                    product
                        .recs("seller_ids")
                        .await?
                        .call(
                            "_get_filtered_supplier",
                            &[
                                rec_ids_value(&line.recs("company_id").await?)?,
                                rec_ids_value(&product)?,
                            ],
                            &vals! {"partner_id": rec_ids_value(&line.recs("partner_id").await?)?},
                        )
                        .await?,
                    &recs.model("product.supplierinfo"),
                );
                // Python: `seller_ids[:1].uom_id or line.product_id.uom_id`
                let first_seller_uom = seller_ids.slice(0, Some(1)).recs("uom_id").await?;
                let uom_id = if first_seller_uom.is_empty() {
                    product.recs("uom_id").await?
                } else {
                    first_seller_uom
                };
                line.set("product_uom_id", m2o_id_value(&uom_id)).await?;
            } else {
                line.set(
                    "product_uom_id",
                    m2o_id_value(&line.recs("product_id").await?.recs("uom_id").await?),
                )
                .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_quantity(self)` (account_move_line.py:1238),
    /// `@api.depends('display_type')`.
    pub async fn _compute_quantity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            if line.get("display_type").await? == v!("product") {
                let quantity = line.get("quantity").await?;
                // Python: `line.quantity = line.quantity if line.quantity else 1`
                line.set(
                    "quantity",
                    if quantity.is_truthy() { quantity } else { Value::from(1) },
                )
                .await?;
            } else {
                line.set("quantity", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sequence(self)` (account_move_line.py:1246),
    /// `@api.depends('display_type')`.
    pub async fn _compute_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let display_type = line.get("display_type").await?;
            let sequence = sequence_of(display_type.as_str().unwrap_or_default());
            line.set("sequence", Value::from(sequence)).await?;
        }
        Ok(Ret::None)
    }
}

/// The `seq_map` of `_compute_sequence` (account_move_line.py:1247): the
/// sequence of a line per its display type (100 otherwise).
pub(crate) fn sequence_of(display_type: &str) -> i64 {
    match display_type {
        "tax" => 10000,
        "rounding" => 11000,
        "payment_term" => 12000,
        _ => 100,
    }
}

// ---------------------------------------------------------------------------
// TOTALS / UNIT PRICE (account_move_line.py:1255-1293).
// ---------------------------------------------------------------------------

method! {
    /// `_compute_totals(self)` (account_move_line.py:1256),
    /// `@api.depends('quantity', 'discount', 'price_unit', 'tax_ids', 'currency_id',
    ///  'document_tax_mode', 'extra_tax_data')`.
    ///
    /// Compute 'price_subtotal' / 'price_total' outside of `_sync_tax_lines` because
    /// those values must be visible for the user on the UI with draft moves and the
    /// dynamic lines are synchronized only when saving the record.
    pub async fn _compute_totals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let account_tax = recs.model("account.tax");
        for line in recs.iter() {
            // TODO remove the need of cogs lines to have a price_subtotal/price_total
            let display_type = line.get("display_type").await?;
            if (display_type != v!("product")
                && display_type != v!("cogs")
                && display_type != v!("non_deductible_product")
                && display_type != v!("non_deductible_product_total"))
                || line.recs("move_id").await?.is_empty()
            {
                line.set("price_total", Value::Bool(false)).await?;
                line.set("price_subtotal", Value::Bool(false)).await?;
                continue;
            }

            // Python: `company = line.company_id or self.env.company`
            let line_company = line.recs("company_id").await?;
            let company = if line_company.is_empty() {
                recs.env().company().await?
            } else {
                line_company
            };
            // Python: `base_line = line.move_id._prepare_product_base_line_for_taxes_computation(line)`
            // (account_move.py:1683, a sibling unit of account.move).
            let mut base_line = call_value(
                line.recs("move_id")
                    .await?
                    .call(
                        "_prepare_product_base_line_for_taxes_computation",
                        &[rec_ids_value(&line)?],
                        &Object::new(),
                    )
                    .await?,
            );
            // Python: `AccountTax._add_tax_details_in_base_line(base_line, company)` and
            // `AccountTax._round_base_lines_tax_details([base_line], company)` mutate the
            // dict in place; the port carries the updated dict back through the return
            // value (the account.tax units' contract — see the status file).
            base_line = call_value_or(
                account_tax
                    .call(
                        "_add_tax_details_in_base_line",
                        &[base_line.clone(), rec_ids_value(&company)?],
                        &Object::new(),
                    )
                    .await?,
                base_line.clone(),
            );
            let rounded_lines = call_value_or(
                account_tax
                    .call(
                        "_round_base_lines_tax_details",
                        &[v!([base_line.clone()]), rec_ids_value(&company)?],
                        &Object::new(),
                    )
                    .await?,
                v!([base_line.clone()]),
            );
            base_line = rounded_lines
                .as_slice()
                .and_then(|lines| lines.first().cloned())
                .unwrap_or(base_line);
            // Python: `base_line['tax_details']['total_excluded_currency']`
            let total_excluded = base_line
                .get("tax_details")
                .and_then(|details| details.get("total_excluded_currency"))
                .cloned()
                .unwrap_or(Value::Bool(false));
            let total_included = base_line
                .get("tax_details")
                .and_then(|details| details.get("total_included_currency"))
                .cloned()
                .unwrap_or(Value::Bool(false));
            line.set("price_subtotal", total_excluded).await?;
            line.set("price_total", total_included).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_price_unit(self)` (account_move_line.py:1275),
    /// `@api.depends('product_id', 'product_uom_id')`.
    pub async fn _compute_price_unit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let display_type = line.get("display_type").await?;
            if line.recs("product_id").await?.is_empty()
                || display_type == v!("line_section")
                || display_type == v!("line_subsection")
                || display_type == v!("line_note")
                || line.get("is_imported").await?.is_truthy()
            {
                continue;
            }
            let mv = line.recs("move_id").await?;
            let document_type = if is_sale_document(&mv, true).await? {
                v!("sale")
            } else if is_purchase_document(&mv, true).await? {
                v!("purchase")
            } else {
                v!("other")
            };
            // Python: `line.product_id._get_tax_included_unit_price(...)`
            let price_unit = call_value(
                line.recs("product_id")
                    .await?
                    .call(
                        "_get_tax_included_unit_price",
                        &[
                            rec_ids_value(&mv.recs("company_id").await?)?,
                            rec_ids_value(&mv.recs("currency_id").await?)?,
                            mv.get("date").await?,
                            document_type,
                        ],
                        &vals! {
                            "fiscal_position": rec_ids_value(&mv.recs("fiscal_position_id").await?)?,
                            "product_uom": rec_ids_value(&line.recs("product_uom_id").await?)?,
                            "document_tax_mode": line.get("document_tax_mode").await?,
                        },
                    )
                    .await?,
            );
            line.set("price_unit", price_unit).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// TAXES (account_move_line.py:1295-1349).
// ---------------------------------------------------------------------------

method! {
    /// `_compute_tax_ids(self)` (account_move_line.py:1296),
    /// `@api.depends('product_id')`.
    pub async fn _compute_tax_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let display_type = line.get("display_type").await?;
            if display_type == v!("line_section")
                || display_type == v!("line_subsection")
                || display_type == v!("line_note")
                || display_type == v!("payment_term")
                || display_type == v!("cogs")
                || line.get("is_imported").await?.is_truthy()
            {
                continue;
            }
            // /!\ Don't remove existing taxes if there is no explicit taxes set on the account.
            let account_taxes = line.recs("account_id").await?.sudo(true).recs("tax_ids").await?;
            if !line.recs("product_id").await?.is_empty()
                || (display_type != v!("discount")
                    && (!account_taxes.is_empty() || line.recs("tax_ids").await?.is_empty()))
            {
                let taxes = match line.call("_get_computed_taxes", &[], &Object::new()).await? {
                    Ret::Records(taxes) => taxes,
                    _ => recs.browse(()),
                };
                line.set("tax_ids", rec_ids_value(&taxes)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_computed_taxes(self)` (account_move_line.py:1305).
    pub async fn _get_computed_taxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let mv = recs.recs("move_id").await?;
        let company = recs.recs("company_id").await?;
        // Python: `self.env['account.tax']._check_company_domain(self.move_id.company_id)`
        let company_domain = call_value(
            recs.model("account.tax")
                .call(
                    "_check_company_domain",
                    &[rec_ids_value(&mv.recs("company_id").await?)?],
                    &Object::new(),
                )
                .await?,
        );
        let company_domain = Domain::new(&company_domain)?;
        let all_account_taxes = recs.recs("account_id").await?.sudo(true).recs("tax_ids").await?;
        let tax_ids = if is_sale_document(&mv, true).await? {
            // Out invoice.
            let filtered_taxes_id = recs
                .recs("product_id")
                .await?
                .sudo(true)
                .recs("taxes_id")
                .await?
                .filtered_domain(&company_domain)
                .await?;
            let account_taxes = all_account_taxes
                .filtered(|tax| {
                    Box::pin(async move { Ok(tax.get("type_tax_use").await? == v!("sale")) })
                })
                .await?;
            let mut tax_ids = if !filtered_taxes_id.is_empty() { filtered_taxes_id } else { account_taxes };

            if tax_ids.is_empty()
                && recs.recs("product_id").await?.is_empty()
                && recs
                    .env()
                    .context()
                    .get("from_invoice_tab")
                    .map_or(false, Value::is_truthy)
                && !mv.get("quick_edit_mode").await?.is_truthy()
            {
                tax_ids = company.recs("account_sale_tax_id").await?;
            }
            tax_ids
        } else if is_purchase_document(&mv, true).await? {
            // In invoice.
            let filtered_supplier_taxes_id = recs
                .recs("product_id")
                .await?
                .sudo(true)
                .recs("supplier_taxes_id")
                .await?
                .filtered_domain(&company_domain)
                .await?;
            let account_taxes = all_account_taxes
                .filtered(|tax| {
                    Box::pin(async move { Ok(tax.get("type_tax_use").await? == v!("purchase")) })
                })
                .await?;
            // Default company purchase tax is intentionally omitted; the predictive
            // billing system handles vendor bill tax suggestion.
            if !filtered_supplier_taxes_id.is_empty() {
                filtered_supplier_taxes_id
            } else {
                account_taxes
            }
        } else if recs
            .env()
            .context()
            .get("account_default_taxes")
            .map_or(false, Value::is_truthy)
        {
            all_account_taxes
        } else if recs
            .env()
            .context()
            .get("skip_computed_taxes")
            .map_or(false, Value::is_truthy)
            || call_value(mv.call("is_entry", &[], &Object::new()).await?).is_truthy()
        {
            recs.browse(())
        } else {
            all_account_taxes
        };

        let mut tax_ids = tax_ids;
        if !company.is_empty() && !tax_ids.is_empty() {
            tax_ids = call_recs(
                tax_ids
                    .call("_filter_taxes_by_company", &[rec_ids_value(&company)?], &Object::new())
                    .await?,
                &recs.model("account.tax"),
            );
        }

        let fiscal_position = mv.recs("fiscal_position_id").await?;
        if !tax_ids.is_empty() && !fiscal_position.is_empty() {
            tax_ids = call_recs(
                fiscal_position
                    .call("map_tax", &[rec_ids_value(&tax_ids)?], &Object::new())
                    .await?,
                &recs.model("account.tax"),
            );
        }

        if tax_ids.is_empty() {
            Ok(Ret::Value(Value::Bool(false)))
        } else {
            Ok(Ret::Records(tax_ids.with_env(recs.env().clone())))
        }
    }
}

method! {
    /// `_get_default_taxes_on_vat_disabled(self)` (account_move_line.py:1343).
    ///
    /// Return the taxes that will be applied on invoices if company is not subject
    /// to VAT. Can be overridden by localisations to set taxes as per their
    /// requirements.
    pub async fn _get_default_taxes_on_vat_disabled(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(recs.recs("company_id").await?.recs("account_sale_tax_id").await?.into())
    }
}

// ---------------------------------------------------------------------------
// DISCOUNT ALLOCATION (account_move_line.py:1351-1447).
// ---------------------------------------------------------------------------

method! {
    /// `_compute_discount_allocation_key(self)` (account_move_line.py:1352),
    /// `@api.depends('account_id', 'company_id')`.
    pub async fn _compute_discount_allocation_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            if line.get("display_type").await? == v!("discount") {
                // Python builds a `frozendict`; the port stores the same mapping
                // as a JSON object (see the status file).
                line.set(
                    "discount_allocation_key",
                    v!({
                        "account_id": m2o_id_value(&line.recs("account_id").await?),
                        "move_id": m2o_id_value(&line.recs("move_id").await?),
                        "currency_rate": line.get("currency_rate").await?,
                    }),
                )
                .await?;
            } else {
                line.set("discount_allocation_key", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_discount_allocation_needed(self)` (account_move_line.py:1373),
    /// `@api.depends('account_id', 'company_id', 'currency_rate', 'move_id.line_ids.account_id',
    ///  'move_id.line_ids.discount', 'move_id.line_ids.quantity', 'move_id.line_ids.price_unit',
    ///  'move_id.line_ids.tax_ids', 'move_id.line_ids.analytic_distribution')`.
    pub async fn _compute_discount_allocation_needed(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let account_tax = recs.model("account.tax");

        // Python: `line2discounted_amount = {line: [(account, amount_currency, amount), ...]}`
        let mut line2discounted_amount: HashMap<String, Vec<(Value, f64, f64)>> = HashMap::new();
        // Python: `cumulated_discounts = defaultdict(float)`, keyed by `(line.move_id, line.account_id)`.
        let mut cumulated_discounts: HashMap<String, f64> = HashMap::new();
        for line in recs.mapped_recs("move_id").await?.recs("line_ids").await?.iter() {
            let discount_allocation_account = discount_allocation_account_of(recs, &line).await?;
            let discount = line.get("discount").await?.as_f64().unwrap_or(0.0);
            if !(line.get("display_type").await? == v!("product")
                && discount != 0.0
                && !discount_allocation_account.is_empty()
                && line.recs("account_id").await? != discount_allocation_account)
            {
                continue;
            }
            // Python: `group_key = (line.move_id, line.account_id)`
            let group_key = Value::Tuple(vec![
                rec_ids_value(&line.recs("move_id").await?)?,
                rec_ids_value(&line.recs("account_id").await?)?,
            ]);
            let group_key = value_key(&group_key);
            // Python: `previous_amount_currency = line.currency_id.round(cumulated_discounts[group_key])`
            let previous_amount_currency = call_value(
                line.recs("currency_id")
                    .await?
                    .call(
                        "round",
                        &[Value::from(cumulated_discounts.get(&group_key).copied().unwrap_or(0.0))],
                        &Object::new(),
                    )
                    .await?,
            );
            let previous = previous_amount_currency.as_f64().unwrap_or(0.0);
            let cumulated = cumulated_discounts.entry(group_key).or_insert(0.0);
            *cumulated += get_discount_before_rounding(&account_tax, &line).await?;
            let cumulated_discount = *cumulated;
            // Python: `cumulated_amount_currency = line.currency_id.round(cumulated_discounts[group_key])`
            let cumulated_amount_currency = call_value(
                line.recs("currency_id")
                    .await?
                    .call("round", &[Value::from(cumulated_discount)], &Object::new())
                    .await?,
            );
            let cumulated_amount = cumulated_amount_currency.as_f64().unwrap_or(0.0);
            let amount_currency = cumulated_amount - previous;
            // Python:
            // `amount = (line.company_currency_id.round(cumulated_amount_currency / line.currency_rate)
            //           - line.company_currency_id.round(previous_amount_currency / line.currency_rate))`
            let currency_rate = line.get("currency_rate").await?.as_f64().unwrap_or(0.0);
            let rounded_cumulated = call_value(
                line.recs("company_currency_id")
                    .await?
                    .call("round", &[Value::from(cumulated_amount / currency_rate)], &Object::new())
                    .await?,
            )
            .as_f64()
            .unwrap_or(0.0);
            let rounded_previous = call_value(
                line.recs("company_currency_id")
                    .await?
                    .call("round", &[Value::from(previous / currency_rate)], &Object::new())
                    .await?,
            )
            .as_f64()
            .unwrap_or(0.0);
            let amount = rounded_cumulated - rounded_previous;
            if amount_currency != 0.0 || amount != 0.0 {
                line2discounted_amount.insert(
                    value_key(&rec_ids_value(&line)?),
                    vec![
                        (rec_ids_value(&line.recs("account_id").await?)?, amount_currency, amount),
                        (
                            rec_ids_value(&discount_allocation_account)?,
                            -amount_currency,
                            -amount,
                        ),
                    ],
                );
            }
        }

        // Python: `distribution_totals = defaultdict(lambda: defaultdict(float))`, keyed by
        // the allocation-key frozendict then by analytic account id.
        let mut distribution_totals: HashMap<String, HashMap<String, f64>> = HashMap::new();
        for (line_key, discounted_amounts) in &line2discounted_amount {
            let line = recs.browse(ids_of_value(&Value::from(line_key.as_str())));
            let move_id = m2o_id_value(&line.recs("move_id").await?);
            let currency_rate = line.get("currency_rate").await?;
            for (account, _amount_currency, amount) in discounted_amounts {
                // Python: `(line.analytic_distribution or {}).items()`
                let distribution = line
                    .get("analytic_distribution")
                    .await?
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                for (analytic_account_id, percentage) in &distribution {
                    let weighted_amount = amount * percentage.as_f64().unwrap_or(0.0) / 100.0;
                    let key = v!({
                        "move_id": move_id.clone(),
                        "account_id": account.clone(),
                        "currency_rate": currency_rate.clone(),
                    });
                    *distribution_totals
                        .entry(value_key(&key))
                        .or_default()
                        .entry(analytic_account_id.clone())
                        .or_insert(0.0) += weighted_amount;
                }
            }
        }

        for line in recs.iter() {
            line.set("discount_allocation_dirty", Value::Bool(true)).await?;
            let line_key = value_key(&rec_ids_value(&line)?);
            let Some(discounted_amounts) = line2discounted_amount.get(&line_key) else {
                line.set("discount_allocation_needed", Value::Bool(false)).await?;
                continue;
            };

            // Python: `discount_allocation_needed = {key_needed: frozendict({...})}`, finally
            // stored as `list(discount_allocation_needed.items())` — the port keeps that
            // list-of-pairs shape (the field is a Json one).
            let mut discount_allocation_needed: Vec<Value> = Vec::new();
            let mv = line.recs("move_id").await?;
            let move_id = m2o_id_value(&mv);
            let origin_move_id =
                origin_id_of(&mv).map(Value::Int).unwrap_or(Value::Bool(false));
            for (account, amount_currency, amount) in discounted_amounts {
                let key = v!({
                    "move_id": move_id.clone(),
                    "account_id": account.clone(),
                    "currency_rate": line.get("currency_rate").await?,
                });
                let dist = distribution_totals.get(&value_key(&key)).cloned().unwrap_or_default();
                // Python: `total = sum(dist.values()) or 1  # avoid division by zero`
                let total: f64 = dist.values().sum();
                let total = if total == 0.0 { 1.0 } else { total };
                // Python: `key_needed = frozendict({... _origin.id ...}) if not line.move_id.id else key`
                let key_needed =
                    if mv.ids().first().and_then(Id::as_i64).is_none() {
                        v!({
                            "move_id": origin_move_id.clone(),
                            "account_id": account.clone(),
                            "currency_rate": line.get("currency_rate").await?,
                        })
                    } else {
                        key.clone()
                    };
                let mut analytic_distribution = Object::new();
                for (analytic_account_id, value) in &dist {
                    analytic_distribution.insert(
                        analytic_account_id.clone(),
                        Value::from(100.0 * value / total),
                    );
                }
                let needed = v!({
                    "display_type": "discount",
                    "name": "Discount",
                    "amount_currency": Value::from(*amount_currency),
                    "balance": Value::from(*amount),
                    "analytic_distribution": analytic_distribution,
                });
                discount_allocation_needed.push(Value::Tuple(vec![key_needed, needed]));
            }
            line.set(
                "discount_allocation_needed",
                Value::from_vec(discount_allocation_needed),
            )
            .await?;
        }
        Ok(Ret::None)
    }
}

/// The `discount_allocation_account := line.move_id._get_discount_allocation_account()`
/// walrus of `_compute_discount_allocation_needed` (account_move.py:7858, a
/// sibling unit of account.move): an empty recordset when the call returns False.
async fn discount_allocation_account_of(recs: &Records, line: &Records) -> OdooResult<Records> {
    Ok(call_recs(
        line.recs("move_id")
            .await?
            .call("_get_discount_allocation_account", &[], &Object::new())
            .await?,
        &recs.model("account.account"),
    ))
}

/// The `_get_discount_before_rounding(line)` closure of
/// `_compute_discount_allocation_needed` (account_move_line.py:1373).
async fn get_discount_before_rounding(
    account_tax: &Records,
    line: &Records,
) -> OdooResult<f64> {
    let company = line.recs("company_id").await?;
    let mut base_line = call_value(
        line.recs("move_id")
            .await?
            .call(
                "_prepare_product_base_line_for_taxes_computation",
                &[rec_ids_value(line)?],
                &Object::new(),
            )
            .await?,
    );
    // Python: `base_line['discount'] = 0.0`
    if let Some(base_line_obj) = base_line.as_object_mut() {
        base_line_obj.insert("discount".to_string(), Value::from(0.0));
    }
    base_line = call_value_or(
        account_tax
            .call(
                "_add_tax_details_in_base_line",
                &[base_line.clone(), rec_ids_value(&company)?],
                &Object::new(),
            )
            .await?,
        base_line,
    );
    // Python: `base_line['tax_details']['raw_total_excluded_currency']`
    let price_subtotal = base_line
        .get("tax_details")
        .and_then(|details| details.get("raw_total_excluded_currency"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let direction_sign = line
        .recs("move_id")
        .await?
        .get("direction_sign")
        .await?
        .as_f64()
        .unwrap_or(0.0);
    let discount = line.get("discount").await?.as_f64().unwrap_or(0.0);
    Ok(direction_sign * price_subtotal * discount / 100.0)
}

// ---------------------------------------------------------------------------
// EARLY PAYMENT DISCOUNT KEY (account_move_line.py:1449-1462).
// ---------------------------------------------------------------------------

method! {
    /// `_compute_epd_key(self)` (account_move_line.py:1450),
    /// `@api.depends('tax_ids', 'account_id', 'company_id')`.
    pub async fn _compute_epd_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let pay_term = line
                .recs("move_id")
                .await?
                .recs("invoice_payment_term_id")
                .await?;
            let early_discount = pay_term.get("early_discount").await?.is_truthy();
            let early_pay_discount_computation = pay_term.get("early_pay_discount_computation").await?;
            if line.get("display_type").await? == v!("epd")
                && early_discount
                && early_pay_discount_computation == v!("mixed")
            {
                // Python: `[Command.set(line.tax_ids.ids)]` — the command triple
                // `(6, 0, ids)` of `odoo.orm.commands`.
                let command_triple = |ids: Vec<i64>| {
                    let (command, res_id, payload) = odoo_orm::commands::set(ids);
                    Value::Tuple(vec![Value::Int(command.code()), Value::Int(res_id), payload])
                };
                let tax_ids = line
                    .recs("tax_ids")
                    .await?
                    .ids()
                    .iter()
                    .filter_map(Id::as_i64)
                    .collect::<Vec<_>>();
                let tax_tag_ids = line
                    .recs("tax_tag_ids")
                    .await?
                    .ids()
                    .iter()
                    .filter_map(Id::as_i64)
                    .collect::<Vec<_>>();
                line.set(
                    "epd_key",
                    v!({
                        "account_id": m2o_id_value(&line.recs("account_id").await?),
                        "analytic_distribution": line.get("analytic_distribution").await?,
                        "tax_ids": Value::from_vec(vec![command_triple(tax_ids)]),
                        "tax_tag_ids": Value::from_vec(vec![command_triple(tax_tag_ids)]),
                        "move_id": m2o_id_value(&line.recs("move_id").await?),
                    }),
                )
                .await?;
            } else {
                line.set("epd_key", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}
