//! The analytic distribution methods of `account.move.line`
//! (`odoo/addons/account/models/account_move_line.py` lines 3590-3723): the
//! validation of the distribution, the creation of the analytic lines and the
//! rounding of their amounts.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::method::{Params, Ret};
use odoo_orm::method;
use odoo_orm::records::Records;

use super::helpers::{call_value, dict_get, ids_value, m2o_id_value, val_f64};

// ---------------------------------------------------------------------------
// `_validate_analytic_distribution` (account_move_line.py:3590).
// ---------------------------------------------------------------------------

method! {
    /// `_validate_analytic_distribution()` (account_move_line.py:3590):
    /// validate the analytic distribution of the product lines, raising a
    /// `ValidationError` on a single move or a `RedirectWarning` listing the
    /// offending lines otherwise.
    pub async fn _validate_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut lines_with_missing_analytic_distribution = recs.model("account.move.line");
        let product_lines = recs
            .filtered(|line| {
                Box::pin(async move { Ok(line.get("display_type").await? == v!("product")) })
            })
            .await?;
        for line in product_lines.iter() {
            let move_id = line.recs("move_id").await?;
            // 'invoice' if line.move_id.is_sale_document(True) else 'bill' if
            // line.move_id.is_purchase_document(True) else 'general'
            let is_sale = call_value(
                move_id.call("is_sale_document", &[Value::Bool(true)], &Object::new()).await?,
                "move.is_sale_document",
            )?
            .is_truthy();
            let is_purchase = call_value(
                move_id.call("is_purchase_document", &[Value::Bool(true)], &Object::new()).await?,
                "move.is_purchase_document",
            )?
            .is_truthy();
            let business_domain = if is_sale {
                "invoice"
            } else if is_purchase {
                "bill"
            } else {
                "general"
            };
            let kwargs = vals! {
                "company_id": m2o_id_value(&line.recs("company_id").await?),
                "product": m2o_id_value(&line.recs("product_id").await?),
                "account": m2o_id_value(&line.recs("account_id").await?),
                "business_domain": business_domain,
            };
            match line.call("_validate_distribution", &[], &kwargs).await {
                Ok(_) => {}
                // except ValidationError
                Err(OdooError::ValidationError(_)) => {
                    lines_with_missing_analytic_distribution =
                        lines_with_missing_analytic_distribution.concat_one(&line)?;
                }
                Err(error) => return Err(error),
            }
        }
        if !lines_with_missing_analytic_distribution.is_empty() {
            let message = "One or more lines require a 100% analytic distribution.";
            if recs.recs("move_id").await?.len() == 1 {
                return Err(OdooError::validation(message));
            }
            let view = recs
                .env()
                .ref_("account.view_move_line_tree", true)
                .await?
                .ok_or_else(|| OdooError::internal("account.view_move_line_tree not found"))?;
            let action = vals! {
                "view_mode": "list",
                "name": "Items With Missing Analytic Distribution",
                "res_model": "account.move.line",
                "type": "ir.actions.act_window",
                "domain": v!([v!(["id", "in", ids_value(&lines_with_missing_analytic_distribution)])]),
                "views": Value::from_vec(vec![Value::from_vec(vec![view.id()?.to_value(), v!("list")])]),
            };
            return Err(OdooError::RedirectWarning {
                message: message.to_string(),
                action: Value::Object(action),
                button_text: "See items".to_string(),
                additional_context: Value::Null,
            });
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_create_analytic_lines` / `_prepare_analytic_lines`
// (account_move_line.py:3623-3649).
// ---------------------------------------------------------------------------

method! {
    /// `_create_analytic_lines()` (account_move_line.py:3623): create analytic
    /// items upon validation of an account.move.line having an analytic
    /// distribution.
    pub async fn _create_analytic_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("_validate_analytic_distribution", &[], &Object::new()).await?;
        let mut analytic_line_vals: Vec<Value> = Vec::new();
        for line in recs.iter() {
            let ret = line.call("_prepare_analytic_lines", &[], &Object::new()).await?;
            let values = match ret {
                Ret::Value(Value::Array(items)) => items,
                _ => return Err(OdooError::internal("_prepare_analytic_lines did not return a list")),
            };
            analytic_line_vals.extend(values);
        }
        // context = dict(self.env.context)
        // context.pop('default_account_id', None)
        // context['skip_analytic_sync'] = True
        let mut context = recs.env().context().clone();
        context.shift_remove("default_account_id");
        context.insert("skip_analytic_sync".to_string(), Value::Bool(true));
        let analytic_line_vals = analytic_line_vals
            .into_iter()
            .map(|values| Object::from_value(&values))
            .collect::<OdooResult<Vec<_>>>()?;
        recs.model("account.analytic.line").with_context(context).create(analytic_line_vals).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_prepare_analytic_lines()` (account_move_line.py:3636): the values of
    /// the analytic lines to create for this (singleton) line.
    pub async fn _prepare_analytic_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let mut analytic_line_vals: Vec<Value> = Vec::new();
        let analytic_distribution = recs.get("analytic_distribution").await?;
        if analytic_distribution.is_truthy() {
            // distribution_on_each_plan corresponds to the proportion that is
            // distributed to each plan to be able to give the real amount when
            // we achieve a 100% distribution
            let mut distribution_on_each_plan: HashMap<String, f64> = HashMap::new();
            if let Some(distribution) = analytic_distribution.as_object() {
                for (account_ids, distribution_value) in distribution {
                    let distribution = distribution_value.to_f64().ok_or_else(|| {
                        OdooError::internal(format!(
                            "analytic_distribution values must be numbers, got {}",
                            distribution_value.py_repr(),
                        ))
                    })?;
                    let line_values = prepare_analytic_distribution_line_impl(
                        recs,
                        distribution,
                        account_ids,
                        &mut distribution_on_each_plan,
                    )
                    .await?;
                    let amount = dict_get(&line_values, "amount")?;
                    let company_currency_id = recs.recs("company_currency_id").await?;
                    let not_zero = match amount.to_f64() {
                        Some(amount) => !super::helpers::currency_is_zero(&company_currency_id, amount).await?,
                        None => amount.is_truthy(),
                    };
                    if not_zero {
                        analytic_line_vals.push(line_values);
                    }
                }
            }
            round_analytic_distribution_line_impl(recs, &mut analytic_line_vals).await?;
        }
        Ok(Ret::Value(Value::from_vec(analytic_line_vals)))
    }
}

// ---------------------------------------------------------------------------
// `_prepare_analytic_distribution_line` (account_move_line.py:3651).
// ---------------------------------------------------------------------------

/// The body of `_prepare_analytic_distribution_line(distribution, account_ids,
/// distribution_on_each_plan)` (account_move_line.py:3651): the values used to
/// create an account.analytic.line. The plan accumulation dict is keyed by the
/// id strings of the `root_plan_id` recordsets (a dict keyed by recordsets in
/// Python; see the status file).
pub(crate) async fn prepare_analytic_distribution_line_impl(
    recs: &Records,
    distribution: f64,
    account_ids: &str,
    distribution_on_each_plan: &mut HashMap<String, f64>,
) -> OdooResult<Value> {
    recs.ensure_one()?;
    let mut account_field_values = Object::new();
    // decimal_precision = self.env['decimal.precision'].precision_get('Percentage Analytic')
    let ret = recs
        .model("decimal.precision")
        .call("precision_get", &[v!("Percentage Analytic")], &Object::new())
        .await?;
    let decimal_precision = call_value(ret, "decimal.precision.precision_get")?.as_i64().unwrap_or(2);
    let mut amount = 0.0f64;
    // self.env['account.analytic.account'].browse(map(int, account_ids.split(","))).exists()
    let ids = account_ids
        .split(',')
        .filter_map(|part| part.trim().parse::<i64>().ok())
        .collect::<Vec<_>>();
    let accounts = recs.model("account.analytic.account").browse(ids).exists().await?;
    for account in accounts.iter() {
        let root_plan_id = account.recs("root_plan_id").await?;
        let plan_key = plan_key_of(&root_plan_id);
        let distribution_plan = distribution_on_each_plan.get(&plan_key).copied().unwrap_or(0.0) + distribution;
        if odoo_tools::float_utils::float_compare(distribution_plan, 100.0, Some(decimal_precision), None)?
            == 0
        {
            amount = -recs.get("balance").await?.to_f64().unwrap_or(0.0)
                * (100.0 - distribution_on_each_plan.get(&plan_key).copied().unwrap_or(0.0))
                / 100.0;
        } else {
            amount = -recs.get("balance").await?.to_f64().unwrap_or(0.0) * distribution / 100.0;
        }
        distribution_on_each_plan.insert(plan_key, distribution_plan);
        // account_field_values[account.plan_id._column_name()] = account.id
        let plan_id = account.recs("plan_id").await?;
        let ret = plan_id.call("_column_name", &[], &Object::new()).await?;
        let column_name = call_value(ret, "plan_id._column_name")?.to_string();
        account_field_values.insert(column_name, account.id()?.to_value());
    }
    // default_name = self.name or (self.ref or '/' + ' -- ' +
    //     (self.partner_id and self.partner_id.name or '/'))
    let name = recs.get("name").await?;
    let reference = recs.get("ref").await?;
    let partner = recs.recs("partner_id").await?;
    let default_name = if name.is_truthy() {
        name
    } else {
        let reference = if reference.is_truthy() { reference.to_string() } else { "/".to_string() };
        let partner_name = if !partner.is_empty() {
            let partner_name = partner.get("name").await?;
            if partner_name.is_truthy() { partner_name.to_string() } else { "/".to_string() }
        } else {
            "/".to_string()
        };
        Value::from(format!("{reference} -- {partner_name}"))
    };
    let product_id = recs.recs("product_id").await?;
    let product_uom_id = recs.recs("product_uom_id").await?;
    let move_id = recs.recs("move_id").await?;
    let invoice_user_id = move_id.recs("invoice_user_id").await?;
    let company_id = recs.recs("company_id").await?;
    // 'category': 'invoice' if self.move_id.is_sale_document() else
    //     'vendor_bill' if self.move_id.is_purchase_document() else 'other'
    let category = if call_value(
        move_id.call("is_sale_document", &[], &Object::new()).await?,
        "move.is_sale_document",
    )?
    .is_truthy()
    {
        "invoice"
    } else if call_value(
        move_id.call("is_purchase_document", &[], &Object::new()).await?,
        "move.is_purchase_document",
    )?
    .is_truthy()
    {
        "vendor_bill"
    } else {
        "other"
    };
    let mut line_values = vals! {
        "name": default_name,
        "date": recs.get("date").await?,
        "partner_id": m2o_id_value(&partner),
        "unit_amount": recs.get("quantity").await?,
        "product_id": m2o_id_value(&product_id),
        "product_uom_id": m2o_id_value(&product_uom_id),
        "amount": Value::from(amount),
        "general_account_id": m2o_id_value(&recs.recs("account_id").await?),
        "ref": reference,
        "move_line_id": recs.id()?.to_value(),
        "user_id": m2o_id_value(&invoice_user_id),
        "company_id": m2o_id_value(&company_id),
        "category": category,
    };
    // Python: 'user_id': self.move_id.invoice_user_id.id or self.env.uid
    if !invoice_user_id.is_empty() {
        // keep the record id
    } else {
        line_values.insert("user_id".to_string(), Value::Int(recs.env().uid()));
    }
    // Python: 'company_id': self.company_id.id or self.env.company.id
    if company_id.is_empty() {
        let env_company = recs.env().company().await?;
        line_values.insert("company_id".to_string(), m2o_id_value(&env_company));
    }
    for (key, value) in account_field_values {
        line_values.insert(key, value);
    }
    Ok(Value::Object(line_values))
}

method! {
    /// `_prepare_analytic_distribution_line(distribution, account_ids,
    /// distribution_on_each_plan)` (account_move_line.py:3651). The plan
    /// accumulation dict is mutated across the calls of
    /// `_prepare_analytic_lines`, which a `Value` argument cannot carry: the
    /// registered form is a stub, the ported logic is
    /// [`prepare_analytic_distribution_line_impl`].
    pub async fn _prepare_analytic_distribution_line(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): account_move_line.py:3651 the mutable distribution_on_each_plan dict \
             (keyed by root_plan_id recordsets in Python) cannot travel through the method! \
             calling convention; the ported logic is \
             analytic::prepare_analytic_distribution_line_impl"
        )
    }
}

/// The key a plan recordset stands under in `distribution_on_each_plan`
/// (Python: the recordset itself).
fn plan_key_of(plan: &Records) -> String {
    ids_value(plan).py_repr()
}

// ---------------------------------------------------------------------------
// `_related_analytic_distribution` / `_update_analytic_distribution`
// (account_move_line.py:3685-3697).
// ---------------------------------------------------------------------------

method! {
    /// `_related_analytic_distribution()` (account_move_line.py:3685): the
    /// analytic distribution set on the record which triggered the creation of
    /// this line.
    pub async fn _related_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_update_analytic_distribution()` (account_move_line.py:3689): recompute
    /// the distribution from the analytic lines already linked to `self`.
    pub async fn _update_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().context().get("skip_analytic_sync").map_or(false, Value::is_truthy) {
            return Ok(Ret::None);
        }
        for line in recs.iter() {
            let mut distribution = Object::new();
            for analytic_line in line.recs("analytic_line_ids").await?.iter() {
                let ret = analytic_line.call("_get_distribution_key", &[], &Object::new()).await?;
                let key = call_value(ret, "analytic_line._get_distribution_key")?.to_string();
                let amount = val_f64(&analytic_line.get("amount").await?, "analytic_line.amount")?;
                let balance = line.get("balance").await?;
                // -analytic_line.amount / line.balance * 100 if line.balance else 100
                let value = if balance.is_truthy() {
                    Value::from(-amount / balance.to_f64().unwrap_or(1.0) * 100.0)
                } else {
                    v!(100)
                };
                distribution.insert(key, value);
            }
            line.with_context(vals! {"skip_analytic_sync": true})
                .set("analytic_distribution", Value::Object(distribution))
                .await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_round_analytic_distribution_line` (account_move_line.py:3699).
// ---------------------------------------------------------------------------

/// The body of `_round_analytic_distribution_line`: round the analytic lines
/// amount, and cancel the rounding error. The dicts are mutated, as in Python.
pub(crate) async fn round_analytic_distribution_line_impl(
    recs: &Records,
    analytic_lines_vals: &mut [Value],
) -> OdooResult<()> {
    if analytic_lines_vals.is_empty() {
        return Ok(());
    }
    let company_currency_id = recs.recs("company_currency_id").await?;
    let mut rounding_error = 0.0f64;
    for line in analytic_lines_vals.iter_mut() {
        let amount = val_f64(dict_get(line, "amount")?, "line['amount']")?;
        let rounded_amount = super::helpers::currency_round(&company_currency_id, amount).await?;
        rounding_error += rounded_amount - amount;
        if let Value::Object(values) = line {
            values.insert("amount".to_string(), Value::from(rounded_amount));
        }
    }
    // distributing the rounding error
    let rounding = val_f64(&company_currency_id.get("rounding").await?, "currency.rounding")?;
    let line_count = analytic_lines_vals.len() as f64;
    for line in analytic_lines_vals.iter_mut() {
        if super::helpers::currency_is_zero(&company_currency_id, rounding_error).await? {
            break;
        }
        let amt = super::helpers::currency_round(&company_currency_id, rounding_error / line_count)
            .await?
            .abs()
            .max(rounding);
        let amount = val_f64(dict_get(line, "amount")?, "line['amount']")?;
        if rounding_error < 0.0 {
            if let Value::Object(values) = line {
                values.insert("amount".to_string(), Value::from(amount + amt));
            }
            rounding_error += amt;
        } else {
            if let Value::Object(values) = line {
                values.insert("amount".to_string(), Value::from(amount - amt));
            }
            rounding_error -= amt;
        }
    }
    Ok(())
}

method! {
    /// `_round_analytic_distribution_line(analytic_lines_vals)`
    /// (account_move_line.py:3699): the dicts are mutated in place by the
    /// Python method; the port mutates the objects of the array it is given
    /// and returns them (Python returns `None` — see the status file).
    pub async fn _round_analytic_distribution_line(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let analytic_lines_vals: Value = p.get("analytic_lines_vals", Value::Null)?;
        p.done()?;
        let mut items = analytic_lines_vals
            .as_slice()
            .ok_or_else(|| OdooError::internal("analytic_lines_vals must be a list of dicts"))?
            .to_vec();
        round_analytic_distribution_line_impl(recs, &mut items).await?;
        Ok(Ret::Value(Value::from_vec(items)))
    }
}
