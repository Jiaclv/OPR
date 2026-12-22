//! The COGS / stock helpers of
//! `odoo/addons/account/models/account_move.py` lines 6056-6230 (unit
//! account-mdl-account_move_6): `_create_cogs_lines`, `_get_cogs_common_vals`,
//! `_get_cogs_lines_vals`, `_get_price_difference_lines_vals`,
//! `_update_qty_available` and `_update_standard_price`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::util::{call_bool, call_object, call_value, db_id, float_or_zero, id_value, ret_value};

// ---------------------------------------------------------------------------
// `_create_cogs_lines` (account_move.py:6056-6094)
// ---------------------------------------------------------------------------

method! {
    /// `_create_cogs_lines()`: create the journal items (account.move.line)
    /// corresponding to the Cost of Good Sold lines (COGS) for customer
    /// invoices.
    ///
    /// Example:
    ///
    /// Buy a product having a cost of 9 being a storable product and having a
    /// perpetual valuation in FIFO. Sell this product at a price of 10. The
    /// customer invoice's journal entries looks like:
    ///
    /// ```text
    /// Account                                     | Debit | Credit
    /// ---------------------------------------------------------------
    /// 200000 Product Sales                        |       | 10.0
    /// ---------------------------------------------------------------
    /// 101200 Account Receivable                   | 10.0  |
    /// ---------------------------------------------------------------
    /// ```
    ///
    /// This method creates two additional journal items:
    ///
    /// ```text
    /// ---------------------------------------------------------------
    /// 500000 COGS (stock variation)               | 9.0   |
    /// ---------------------------------------------------------------
    /// 110100 Stock Account                        |       | 9.0
    /// ---------------------------------------------------------------
    /// ```
    ///
    /// Note: COGS are only generated for customer invoices except refund made
    /// to cancel an invoice. (account_move.py:6056)
    pub(crate) async fn _create_cogs_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut lines_vals_list: Vec<Value> = Vec::new();
        for move_ in recs.iter() {
            // Make the loop multi-company safe when accessing models like product.product
            let move_ = move_
                .with_company(&move_.recs("company_id").await?)
                .await?;
            let receipts = v!(true);
            if call_bool(&move_, "is_sale_document", &[receipts.clone()], &Object::new()).await? {
                let vals = ret_value(move_.call("_get_cogs_lines_vals", &[], &Object::new()).await?, "_get_cogs_lines_vals").await?;
                lines_vals_list.extend(vals.as_slice().map(<[Value]>::to_vec).unwrap_or_default());
            }
            if call_bool(&move_, "is_purchase_document", &[receipts], &Object::new()).await?
                && move_.recs("company_id").await?.get("anglo_saxon_accounting").await?.is_truthy()
            {
                let vals = ret_value(
                    move_.call("_get_price_difference_lines_vals", &[], &Object::new()).await?,
                    "_get_price_difference_lines_vals",
                )
                .await?;
                lines_vals_list.extend(vals.as_slice().map(<[Value]>::to_vec).unwrap_or_default());
            }
        }
        Ok(recs.model("account.move.line").create(
            lines_vals_list
                .into_iter()
                .map(|vals| Object::from_value(&vals))
                .collect::<OdooResult<Vec<Object>>>()?,
        )
        .await?
        .into())
    }
}

// ---------------------------------------------------------------------------
// `_get_cogs_common_vals` (account_move.py:6096-6108)
// ---------------------------------------------------------------------------

/// The body of `_get_cogs_common_vals(line)`: the vals shared by the COGS and
/// price-difference lines of one invoice line.
pub(crate) async fn cogs_common_vals(recs: &Records, line: &Records) -> OdooResult<Object> {
    let mut vals = Object::new();
    // 'name': line.name[:64] if line.name else ''
    let name = line.get("name").await?;
    vals.insert(
        "name".to_string(),
        Value::from(match name.as_str() {
            Some(name) if !name.is_empty() => name.chars().take(64).collect::<String>(),
            _ => String::new(),
        }),
    );
    vals.insert("move_id".to_string(), recs.id()?.to_value());
    vals.insert("partner_id".to_string(), id_value(&recs.recs("commercial_partner_id").await?)?);
    vals.insert("product_id".to_string(), id_value(&line.recs("product_id").await?)?);
    vals.insert("product_uom_id".to_string(), id_value(&line.recs("product_uom_id").await?)?);
    vals.insert("quantity".to_string(), line.get("quantity").await?);
    vals.insert("analytic_distribution".to_string(), line.get("analytic_distribution").await?);
    vals.insert("display_type".to_string(), v!("cogs"));
    vals.insert("tax_ids".to_string(), v!([]));
    vals.insert("cogs_origin_id".to_string(), line.id()?.to_value());
    Ok(vals)
}

method! {
    /// `_get_cogs_common_vals(self, line)` (account_move.py:6096).
    pub(crate) async fn _get_cogs_common_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        // a `line` argument travels as its id (the RPC shape of a recordset)
        let line_id: Value = p.get("line", Value::Bool(false))?;
        p.done()?;
        let line = recs
            .model("account.move.line")
            .browse(line_id.as_i64().map(Id::Db).map(|id| vec![id]).unwrap_or_default());
        Ok(Value::Object(cogs_common_vals(recs, &line).await?).into())
    }
}

// ---------------------------------------------------------------------------
// `_get_cogs_lines_vals` (account_move.py:6110-6172)
// ---------------------------------------------------------------------------

method! {
    /// `_get_cogs_lines_vals()`: prepare the COGS journal items
    /// (account.move.line) for a customer invoice: one line crediting the
    /// stock valuation account and one line debiting the expense account, for
    /// each invoice line whose product is valued in real time. Lines already
    /// booked by a previous call (e.g. a revaluation) are taken into account,
    /// so only the remaining delta is returned. The ``cogs_origin_line_id``
    /// context key can be set to only generate the vals for that specific
    /// invoice line instead of all of them.
    ///
    /// TODO: master: this method only ever deals with a single invoice line at
    /// a time; move it to ``account.move.line`` instead of looping over
    /// ``invoice_line_ids`` here. (account_move.py:6110)
    pub(crate) async fn _get_cogs_lines_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let price_unit_prec: i64 = call_value(
            &recs.model("decimal.precision"),
            "precision_get",
            &[v!("Product Price")],
            &Object::new(),
        )
        .await?
        .as_i64()
        .unwrap_or(0);
        let sign: f64 = if recs.get("move_type").await?.as_str() == Some("out_refund") { -1.0 } else { 1.0 };

        let mut invoice_line_ids = recs.recs("invoice_line_ids").await?;
        // if invoice_line_id := self.env.context.get('cogs_origin_line_id'):
        if let Some(invoice_line_id) = recs.env().context().get("cogs_origin_line_id").cloned() {
            if invoice_line_id.is_truthy() {
                invoice_line_ids = recs
                    .model("account.move.line")
                    .browse(invoice_line_id.as_i64().map(Id::Db).map(|id| vec![id]).unwrap_or_default());
            }
        }

        let mut invoice_lines_to_check = recs.recs("line_ids").await?;
        // if line_ids := self.env.context.get('cogs_invoice_line_ids'):
        if let Some(line_ids) = recs.env().context().get("cogs_invoice_line_ids").cloned() {
            if line_ids.is_truthy() {
                invoice_lines_to_check = recs.model("account.move.line").browse(
                    line_ids
                        .as_slice()
                        .map(|ids| ids.iter().filter_map(|id| id.as_i64().map(Id::Db)).collect::<Vec<_>>())
                        .unwrap_or_default(),
                );
            }
        }
        // cogs_by_origin = invoice_lines_to_check.filtered(
        //     lambda l: l.display_type == 'cogs').grouped('cogs_origin_id')
        let cogs_by_origin = invoice_lines_to_check
            .filtered(|l| {
                Box::pin(async move { Ok(l.get("display_type").await?.py_eq(&v!("cogs"))) })
            })
            .await?
            .grouped_field("cogs_origin_id")
            .await?;

        let account_move_line = recs.model("account.move.line");
        let mut lines_vals_list: Vec<Value> = Vec::new();
        for line in invoice_line_ids.iter() {
            if !call_bool(&line, "_use_inventory_valuation", &[], &Object::new()).await? {
                continue;
            }

            // accounts = line.product_id.product_tmpl_id.get_product_accounts(
            //     fiscal_pos=self.fiscal_position_id) — the accounts dict of the
            // dynamic call carries ids (`False` for an empty account)
            let fiscal_pos = id_value(&recs.recs("fiscal_position_id").await?)?;
            let accounts = call_object(
                &line.recs("product_id").await?.recs("product_tmpl_id").await?,
                "get_product_accounts",
                &[],
                &vals! {"fiscal_pos": fiscal_pos},
            )
            .await?;
            let stock_account = accounts.get("stock_valuation").cloned().unwrap_or(Value::Bool(false));
            let mut expense_account = accounts.get("expense").cloned().unwrap_or(Value::Bool(false));
            if !expense_account.is_truthy() {
                expense_account = id_value(&recs.recs("journal_id").await?.recs("default_account_id").await?)?;
            }
            if !stock_account.is_truthy() || !expense_account.is_truthy() {
                continue;
            }

            // `_get_cogs_value` always returns a price in the company currency
            // (standard price, or FIFO/AVCO cost from the stock valuation
            // layers), so the resulting amount below is a `balance`, not an
            // `amount_currency`: let the ORM convert it using the move's
            // currency_rate instead of assigning it to amount_currency directly.
            let price_unit: f64 = float_or_zero(
                &call_value(&line, "_get_cogs_value", &[], &Object::new()).await?,
            );
            // balance = sign * line.product_uom_id._compute_quantity(
            //     line.quantity, line.product_id.uom_id) * price_unit
            let uom_id = id_value(&line.recs("product_id").await?.recs("uom_id").await?)?;
            let qty = float_or_zero(
                &call_value(
                    &line.recs("product_uom_id").await?,
                    "_compute_quantity",
                    &[line.get("quantity").await?, uom_id],
                    &Object::new(),
                )
                .await?,
            );
            let balance = sign * qty * price_unit;
            let company_currency = recs.recs("company_currency_id").await?;
            let price_unit_zero = call_bool(
                &company_currency,
                "is_zero",
                &[Value::from(balance)],
                &Object::new(),
            )
            .await?
                || odoo_tools::float_utils::float_is_zero(price_unit, Some(price_unit_prec), None)?;
            if price_unit_zero {
                continue;
            }

            // cogs_lines = cogs_by_origin.get(line, self.env['account.move.line'])
            // — the Python dict is keyed by the `cogs_origin_id` recordsets;
            // the port compares the canonical JSON of the id value
            let origin_key = Value::Int(db_id(&line.id()?)?).to_json().to_string();
            let cogs_lines = cogs_by_origin
                .iter()
                .find(|(group_key, _)| **group_key == origin_key)
                .map(|(_, (_, group_recs))| group_recs.clone())
                .unwrap_or_else(|| account_move_line.clone());
            let existing_balance = cogs_lines
                .filtered(|l| {
                    let stock_account = stock_account.clone();
                    Box::pin(async move { Ok(l.get("account_id").await?.py_eq(&stock_account)) })
                })
                .await?
                .mapped("balance")
                .await?
                .iter()
                .map(|balance| float_or_zero(balance))
                .sum::<f64>();

            let common_vals = cogs_common_vals(recs, &line).await?;
            let stock_balance = -balance - existing_balance;
            let expense_balance = -stock_balance;
            if !call_bool(&company_currency, "is_zero", &[Value::from(stock_balance)], &Object::new()).await? {
                let mut stock_vals = common_vals.clone();
                stock_vals.insert("price_unit".to_string(), Value::from(price_unit));
                stock_vals.insert("balance".to_string(), Value::from(stock_balance));
                stock_vals.insert("account_id".to_string(), stock_account);
                lines_vals_list.push(Value::Object(stock_vals));
                let mut expense_vals = common_vals;
                expense_vals.insert("price_unit".to_string(), Value::from(-price_unit));
                expense_vals.insert("balance".to_string(), Value::from(expense_balance));
                expense_vals.insert("account_id".to_string(), expense_account);
                lines_vals_list.push(Value::Object(expense_vals));
            }
        }
        Ok(Value::Array(lines_vals_list).into())
    }
}

// ---------------------------------------------------------------------------
// `_get_price_difference_lines_vals` (account_move.py:6174-6202)
// ---------------------------------------------------------------------------

method! {
    /// `_get_price_difference_lines_vals()`: prepare the price difference
    /// journal items (account.move.line) for a vendor bill: for standard cost
    /// products, the stock valuation account is booked at the fixed standard
    /// price, so the gap between that and the actual bill price (discount
    /// included) is redirected to the price difference account.
    /// (account_move.py:6174)
    pub(crate) async fn _get_price_difference_lines_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;

        let company_currency = recs.recs("company_currency_id").await?;
        let mut lines_vals_list: Vec<Value> = Vec::new();
        for line in recs.recs("invoice_line_ids").await?.iter() {
            if !call_bool(&line, "_use_inventory_valuation", &[], &Object::new()).await? {
                continue;
            }
            // pdiff_account = self.fiscal_position_id.map_account(
            //     line.product_id._get_price_diff_account())
            let diff_account = call_value(
                &line.recs("product_id").await?,
                "_get_price_diff_account",
                &[],
                &Object::new(),
            )
            .await?;
            let pdiff_account = call_value(
                &recs.recs("fiscal_position_id").await?,
                "map_account",
                &[diff_account],
                &Object::new(),
            )
            .await?;
            if !pdiff_account.is_truthy() {
                continue;
            }

            // `price_subtotal` is in the move's currency: convert it to company
            // currency with the move's own locked-in rate before comparing it
            // to the (company-currency) standard value.
            let product = line.recs("product_id").await?;
            let standard_value = float_or_zero(
                &call_value(
                    &product.recs("uom_id").await?,
                    "_compute_price",
                    &[product.get("standard_price").await?, id_value(&line.recs("product_uom_id").await?)?],
                    &Object::new(),
                )
                .await?,
            ) * float_or_zero(&line.get("quantity").await?);
            let price_subtotal = float_or_zero(&line.get("price_subtotal").await?);
            let invoice_currency_rate = float_or_zero(&recs.get("invoice_currency_rate").await?);
            let direction_sign = float_or_zero(&recs.get("direction_sign").await?);
            // balance = self.company_currency_id.round(
            //     self.direction_sign * (line.price_subtotal / self.invoice_currency_rate - standard_value))
            let balance = float_or_zero(
                &call_value(
                    &company_currency,
                    "round",
                    &[Value::from(direction_sign * (price_subtotal / invoice_currency_rate - standard_value))],
                    &Object::new(),
                )
                .await?,
            );
            if call_bool(&company_currency, "is_zero", &[Value::from(balance)], &Object::new()).await? {
                continue;
            }

            let common_vals = cogs_common_vals(recs, &line).await?;
            let mut vals = common_vals.clone();
            vals.insert("balance".to_string(), Value::from(balance));
            vals.insert("account_id".to_string(), pdiff_account.clone());
            lines_vals_list.push(Value::Object(vals));
            let mut vals = common_vals;
            vals.insert("balance".to_string(), Value::from(-balance));
            vals.insert("account_id".to_string(), line.get("account_id").await?);
            lines_vals_list.push(Value::Object(vals));
        }
        Ok(Value::Array(lines_vals_list).into())
    }
}

// ---------------------------------------------------------------------------
// `_update_qty_available` (account_move.py:6204-6217)
// ---------------------------------------------------------------------------

method! {
    /// `_update_qty_available(self, reverse=False)` (account_move.py:6204).
    pub(crate) async fn _update_qty_available(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let reverse: bool = p.get("reverse", false)?;
        p.done()?;
        for move_ in recs.iter() {
            let move_type = move_.get("move_type").await?.to_string();
            if !matches!(
                move_type.as_str(),
                "out_invoice" | "out_refund" | "in_invoice" | "in_refund"
            ) {
                continue;
            }
            let mut sign: f64 =
                if matches!(move_type.as_str(), "out_invoice" | "in_refund") { -1.0 } else { 1.0 };
            if reverse {
                sign = -sign;
            }
            for line in move_.recs("invoice_line_ids").await?.iter() {
                let product = line.recs("product_id").await?;
                if line.get("display_type").await?.as_str() != Some("product")
                    || !product.get("is_storable").await?.is_truthy()
                {
                    continue;
                }
                let qty = float_or_zero(
                    &call_value(
                        &line.recs("product_uom_id").await?,
                        "_compute_quantity",
                        &[line.get("quantity").await?, id_value(&product.recs("uom_id").await?)?],
                        &Object::new(),
                    )
                    .await?,
                );
                // line.product_id.sudo().with_company(move.company_id).with_context(
                //     skip_qty_available_update=True,
                // ).qty_available += sign * qty
                let product = product
                    .sudo(true)
                    .with_company(&move_.recs("company_id").await?)
                    .await?
                    .with_context(vals! {"skip_qty_available_update": true});
                let qty_available = float_or_zero(&product.get("qty_available").await?);
                product.set("qty_available", qty_available + sign * qty).await?;
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_update_standard_price` (account_move.py:6219-6230)
// ---------------------------------------------------------------------------

method! {
    /// `_update_standard_price(self, reverse=False)` (account_move.py:6219).
    pub(crate) async fn _update_standard_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let reverse: bool = p.get("reverse", false)?;
        p.done()?;
        let sign: f64 = if reverse { -1.0 } else { 1.0 };
        for move_ in recs.iter() {
            if move_.get("move_type").await?.as_str() != Some("in_invoice") {
                continue;
            }
            for line in move_.recs("invoice_line_ids").await?.iter() {
                let product = line.recs("product_id").await?;
                if line.get("display_type").await?.as_str() != Some("product")
                    || !product.get("is_storable").await?.is_truthy()
                    || product.get("cost_method").await?.as_str() == Some("standard")
                {
                    continue;
                }
                let qty = float_or_zero(
                    &call_value(
                        &line.recs("product_uom_id").await?,
                        "_compute_quantity",
                        &[line.get("quantity").await?, id_value(&product.recs("uom_id").await?)?],
                        &Object::new(),
                    )
                    .await?,
                );
                // line.product_id.sudo().with_company(move.company_id)._update_standard_price(
                //     extra_value=sign * abs(line.balance), extra_quantity=sign * qty,
                // )
                let extra_value = sign * line.get("balance").await?.to_f64().unwrap_or(0.0).abs();
                product
                    .sudo(true)
                    .with_company(&move_.recs("company_id").await?)
                    .await?
                    .call(
                        "_update_standard_price",
                        &[],
                        &vals! {"extra_value": extra_value, "extra_quantity": sign * qty},
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}
