//! The inverse methods of `account.move.line` ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` lines 1781-1854): the
//! partner/product/account changes that requeue computes, the
//! amount-currency/debit/credit sync and the analytic-lines re-creation.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields::field_key;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_tools::sql::SQL;

use super::helpers::{currency_round, ids_list_value_of, is_invoice, origin_db_id, ret_value};

/// `_conditional_add_to_compute(fname, condition)` (account_move_line.py:4180,
/// unit account-mdl-account_move_line_3) inlined at the call sites: the
/// condition is a Python lambda, which cannot travel through a dynamic call.
/// The body is the one of the Python method:
/// ```python
/// field = self._fields[fname]
/// to_reset = self.filtered(lambda line: condition(line)
///                          and not self.env.is_protected(field, line))
/// to_reset.invalidate_recordset([fname])
/// self.env.add_to_compute(field, to_reset)
/// ```
///
/// Deviation: the inlined form skips any later override of
/// `_conditional_add_to_compute` in the MRO (see the status file).
///
/// The condition travels as an `Arc` (the `filtered` predicate calls it once
/// per record).
type ConditionFn = Arc<dyn for<'a> Fn(&'a Records) -> std::pin::Pin<Box<dyn std::future::Future<Output = OdooResult<bool>> + Send + 'a>> + Send + Sync>;

async fn conditional_add_to_compute(
    recs: &Records,
    fname: &str,
    condition: ConditionFn,
) -> OdooResult<()> {
    let field = recs.class().get_field(fname)?.clone();
    let key = field_key(&field.model_name, &field.name);
    let to_reset = recs
        .filtered(|line| {
            let key = key.clone();
            let condition = Arc::clone(&condition);
            Box::pin(async move {
                Ok(condition(line).await? && !line.env().is_protected(&key, line)?)
            })
        })
        .await?;
    // to_reset.invalidate_recordset([fname])
    to_reset
        .call(
            "invalidate_recordset",
            &[Value::from_vec([Value::from(fname)])],
            &Object::new(),
        )
        .await?;
    recs.env().add_to_compute(&key, &to_reset)?;
    Ok(())
}

method! {
    /// `_inverse_partner_id(self)` (account_move_line.py:1782),
    /// `@api.onchange('partner_id')`: recompute the account based on settings.
    pub async fn _inverse_partner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let condition: ConditionFn = Arc::new(|line| {
            Box::pin(async move {
                // line.display_type == 'payment_term'  # recompute based on settings
                Ok(line.get("display_type").await? == v!("payment_term"))
            })
        });
        conditional_add_to_compute(recs, "account_id", condition).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_product_id(self)` (account_move_line.py:1788),
    /// `@api.onchange('product_id')`.
    pub async fn _inverse_product_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if self.product_id or not self.account_id:
        if !recs.recs("product_id").await?.is_empty() || recs.recs("account_id").await?.is_empty() {
            let condition: ConditionFn = Arc::new(|line| {
                Box::pin(async move {
                    // line.display_type == 'product' and line.move_id.is_invoice(True)
                    Ok(line.get("display_type").await? == v!("product")
                        && is_invoice(&line.recs("move_id").await?, true).await?)
                })
            });
            conditional_add_to_compute(recs, "account_id", condition).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_amount_currency(self)` (account_move_line.py:1796),
    /// `@api.onchange('amount_currency', 'currency_id')`.
    /// TODO: delete in master (account_move_line.py:1794)
    pub async fn _inverse_amount_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let balance_key = field_key("account.move.line", "balance");
        for line in recs.iter() {
            let currency = line.recs("currency_id").await?;
            let company_currency = line.recs("company_id").await?.recs("currency_id").await?;
            let balance = line.get("balance").await?;
            let amount_currency = line.get("amount_currency").await?;
            if currency == company_currency && !balance.py_eq(&amount_currency) {
                line.set("balance", amount_currency).await?;
            } else if currency != company_currency
                && !is_invoice(&line.recs("move_id").await?, true).await?
                && !recs.env().is_protected(&balance_key, &line)?
            {
                // line.balance = line.company_id.currency_id.round(
                //     line.amount_currency / line.currency_rate)
                let currency_rate = line.get("currency_rate").await?.to_f64().unwrap_or(0.0);
                let rounded = currency_round(&company_currency, amount_currency.to_f64().unwrap_or(0.0) / currency_rate)
                    .await?;
                line.set("balance", rounded).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_debit(self)` (account_move_line.py:1808), `@api.onchange('debit')`.
    pub async fn _inverse_debit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            let debit = line.get("debit").await?;
            // line.is_storno = line.debit < 0
            let is_storno = debit.to_f64().unwrap_or(0.0) < 0.0;
            line.set("is_storno", is_storno).await?;
            // if line.debit:
            //     line.credit = 0
            if debit.is_truthy() {
                line.set("credit", v!(0)).await?;
            }
            // line.balance = line.debit - line.credit
            let credit = line.get("credit").await?;
            line.set(
                "balance",
                debit.to_f64().unwrap_or(0.0) - credit.to_f64().unwrap_or(0.0),
            )
            .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_credit(self)` (account_move_line.py:1816), `@api.onchange('credit')`.
    pub async fn _inverse_credit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            let credit = line.get("credit").await?;
            // line.is_storno = line.credit < 0
            let is_storno = credit.to_f64().unwrap_or(0.0) < 0.0;
            line.set("is_storno", is_storno).await?;
            // if line.credit:
            //     line.debit = 0
            if credit.is_truthy() {
                line.set("debit", v!(0)).await?;
            }
            // line.balance = line.debit - line.credit
            let debit = line.get("debit").await?;
            line.set(
                "balance",
                debit.to_f64().unwrap_or(0.0) - credit.to_f64().unwrap_or(0.0),
            )
            .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_analytic_distribution(self)` (account_move_line.py:1823):
    /// Unlink and recreate analytic_lines when modifying the distribution.
    pub async fn _inverse_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if self.env.context.get('skip_analytic_sync'):
        //     return
        if recs.env().context().get("skip_analytic_sync").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }
        // lines_to_modify = self.env['account.move.line'].browse([
        //     line.id for line in self if line.parent_state == "posted"
        // ]).with_context(skip_analytic_sync=True)
        let mut posted_ids = Vec::new();
        for line in recs.iter() {
            if line.get("parent_state").await? == v!("posted") {
                posted_ids.push(line.id()?);
            }
        }
        let lines_to_modify = recs
            .browse(posted_ids)
            .with_context(vals! {"skip_analytic_sync": true});
        // old_distributions = dict(self.env.execute_query(SQL(
        //     "SELECT id, analytic_distribution FROM account_move_line WHERE id = ANY(%s)",
        //     self.ids,
        // )))
        let sql = SQL::format(
            "SELECT id, analytic_distribution FROM account_move_line WHERE id = ANY(%s)",
            [odoo_tools::sql::SqlArg::Value(Value::Array(ids_list_value_of(recs)))],
        )?;
        let mut old_distributions: std::collections::HashMap<i64, Value> = std::collections::HashMap::new();
        for row in recs.env().execute_query(&sql).await? {
            if let (Some(id), Some(distribution)) = (row.first().and_then(Value::as_i64), row.get(1)) {
                old_distributions.insert(id, distribution.clone());
            }
        }
        // for line in self:
        //     line.analytic_distribution = self._merge_distribution(
        //         old_distribution=old_distributions.get(line._origin.id) or {},
        //         new_distribution=line.analytic_distribution or {},
        //     )
        for line in recs.iter() {
            let old_distribution = match origin_db_id(&line) {
                Some(id) => old_distributions.get(&id).cloned().unwrap_or(Value::Bool(false)),
                None => Value::Bool(false),
            };
            let old_distribution = if old_distribution.is_truthy() {
                old_distribution
            } else {
                Value::Object(Object::new())
            };
            let new_distribution = line.get("analytic_distribution").await?;
            let new_distribution = if new_distribution.is_truthy() {
                new_distribution
            } else {
                Value::Object(Object::new())
            };
            let kwargs = vals! {
                "old_distribution": old_distribution,
                "new_distribution": new_distribution,
            };
            // `self._merge_distribution(...)` (analytic_mixin.py:292, the
            // analytic addon): the merged distribution comes back as a dict.
            let merged = ret_value(
                recs.call("_merge_distribution", &[], &kwargs).await?,
                "account.move.line._merge_distribution",
            )?;
            line.set("analytic_distribution", merged).await?;
        }
        // lines_to_modify.analytic_line_ids.unlink()
        lines_to_modify.recs("analytic_line_ids").await?.call("unlink", &[], &Object::new()).await?;
        // lines_to_modify._create_analytic_lines()
        //   (account_move_line.py:3623, unit account-mdl-account_move_line_3)
        lines_to_modify.call("_create_analytic_lines", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_account_id(self)` (account_move_line.py:1843),
    /// `@api.onchange('account_id')`.
    pub async fn _inverse_account_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self._inverse_analytic_distribution() — the chain call keeps any
        // later override of the method in the MRO.
        recs.call("_inverse_analytic_distribution", &[], &Object::new()).await?;
        let condition: ConditionFn = Arc::new(|line| {
            Box::pin(async move {
                // line.account_id.sudo().tax_ids.filtered(
                //     lambda tax: tax.company_id == line.company_id)
                // and not line.product_id.sudo().taxes_id.filtered(
                //     lambda tax: tax.company_id == line.company_id)
                let company = line.recs("company_id").await?;
                let account_taxes = line
                    .sudo(true)
                    .recs("account_id")
                    .await?
                    .recs("tax_ids")
                    .await?
                    .filtered(|tax| {
                        let company = company.clone();
                        Box::pin(async move { Ok(tax.recs("company_id").await? == company) })
                    })
                    .await?;
                let product_taxes = line
                    .sudo(true)
                    .recs("product_id")
                    .await?
                    .recs("taxes_id")
                    .await?
                    .filtered(|tax| {
                        let company = company.clone();
                        Box::pin(async move { Ok(tax.recs("company_id").await? == company) })
                    })
                    .await?;
                Ok(!account_taxes.is_empty() && product_taxes.is_empty())
            })
        });
        conditional_add_to_compute(recs, "tax_ids", condition).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_reconciled_lines_ids(self)` (account_move_line.py:1850):
    /// reconcile the lines selected by the inverse of the m2m.
    pub async fn _inverse_reconciled_lines_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self._reconcile_plan([
        //     line + line.reconciled_lines_ids
        //     for line in self.filtered('reconciled_lines_ids')
        // ])
        // `_reconcile_plan` (account_move_line.py:3179) belongs to unit
        // account-mdl-account_move_line_3; a recordset cannot travel through a
        // dynamic call, so each plan group travels as its ids (the RPC
        // convention of the dynamic calls — see the status file).
        let filtered = recs.filtered_field("reconciled_lines_ids").await?;
        let mut plan: Vec<Value> = Vec::new();
        for line in filtered.iter() {
            let group = line.concat_one(&line.recs("reconciled_lines_ids").await?)?;
            plan.push(Value::from_vec(ids_list_value_of(&group)));
        }
        recs.call("_reconcile_plan", &[Value::Array(plan)], &Object::new()).await?;
        Ok(Ret::None)
    }
}
