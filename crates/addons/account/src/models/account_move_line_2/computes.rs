//! The computes of `account.move.line` ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` lines 1464-1752): the
//! early-payment-discount needs, the refund flag, the term key, the analytic
//! distribution, the payment date, the exchange moves, the reconciled-lines
//! widget fields, the parent pointer, the follow-up flag and the payment-date
//! search.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::domains::{Domain, NEGATIVE_CONDITION_OPERATORS};
use odoo_orm::fields_temporal::{date_context_today, date_today};
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;
use odoo_orm::records::Records;
use odoo_tools::sql::{SqlArg, SQL};

use super::helpers::{call_value, ids_value, is_invoice, origin_or_self_id, to_date};

method! {
    /// `_compute_epd_needed(self)` (account_move_line.py:1465),
    /// `@api.depends('move_id.needed_terms', 'account_id', 'analytic_distribution',
    /// 'tax_ids', 'tax_tag_ids', 'company_id', 'price_subtotal')`: compute the
    /// early-payment-discount lines each product line needs.
    pub async fn _compute_epd_needed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self.epd_dirty = True
        recs.set("epd_dirty", true).await?;
        // self.epd_needed = False
        recs.set("epd_needed", Value::Bool(false)).await?;

        // candidate_invoice_lines = self.filtered(lambda l: (
        //     l.move_id.invoice_payment_term_id.early_discount
        //     and l.display_type == 'product'
        //     and l.tax_ids
        //     and l.move_id.invoice_payment_term_id.early_pay_discount_computation == 'mixed'
        // ))
        let candidate_invoice_lines = recs
            .filtered(|line| {
                Box::pin(async move {
                    let pay_term = line.recs("move_id").await?.recs("invoice_payment_term_id").await?;
                    Ok(pay_term.get("early_discount").await?.is_truthy()
                        && line.get("display_type").await? == v!("product")
                        && !line.recs("tax_ids").await?.is_empty()
                        && pay_term.get("early_pay_discount_computation").await? == v!("mixed"))
                })
            })
            .await?;
        let _account_tax = recs.model("account.tax");

        // def grouping_function(base_line, tax_data): ... (account_move_line.py:1477)
        // def dispatch_exclude_function(base_line, tax_data): ... (account_move_line.py:1484)
        // Python passes those callables to the `account.tax` computation helpers
        // (`_dispatch_taxes_into_new_base_lines`, `_aggregate_base_lines_tax_details`);
        // a function argument cannot travel through a dynamic call, so the
        // distribution part of the compute stops here (the defaults above stay
        // computed).
        let _ = candidate_invoice_lines;
        todo!(
            "TODO(port): account_move_line.py:1477/1484 passes grouping_function and dispatch_exclude_function \
             to account.tax._dispatch_taxes_into_new_base_lines/_aggregate_base_lines_tax_details \
             (units account-mdl-account_tax*): a function argument cannot travel through a dynamic call"
        )
    }
}

method! {
    /// `_compute_is_refund(self)` (account_move_line.py:1592),
    /// `@api.depends('move_id.move_type', 'balance', 'tax_repartition_line_id', 'tax_ids')`.
    pub async fn _compute_is_refund(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            let mut is_refund = false;
            let move_recs = line.recs("move_id").await?;
            if super::helpers::is_refund(&move_recs).await? {
                is_refund = true;
            } else if move_recs.get("move_type").await? == v!("entry") {
                let tax_repartition_line = line.recs("tax_repartition_line_id").await?;
                if !tax_repartition_line.is_empty() {
                    is_refund = tax_repartition_line.get("document_type").await? == v!("refund");
                } else {
                    // If we have both purchase and sale taxes on a line (which
                    // can happen in bank rec). We choose invoice by default
                    let tax_ids = line.recs("tax_ids").await?;
                    let tax_type = tax_ids.mapped("type_tax_use").await?;
                    let contains = |needle: &str| tax_type.iter().any(|value| value == &Value::from(needle));
                    if contains("sale") && contains("purchase") {
                        is_refund = line.get("credit").await?.py_eq(&v!(0));
                    } else {
                        // `line.tax_ids[:1].type_tax_use`: the falsy value on
                        // an empty selection
                        let first = tax_ids.slice(0, Some(1));
                        let tax_type = if first.is_empty() {
                            Value::Bool(false)
                        } else {
                            first.get("type_tax_use").await?
                        };
                        if (tax_type == v!("sale") && line.get("credit").await?.py_eq(&v!(0)))
                            || (tax_type == v!("purchase") && line.get("debit").await?.py_eq(&v!(0)))
                        {
                            is_refund = true;
                        }
                    }
                }

                if !line.recs("tax_ids").await?.is_empty() && !move_recs.recs("reversed_entry_id").await?.is_empty() {
                    is_refund = !is_refund;
                }
            }
            line.set("is_refund", is_refund).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_term_key(self)` (account_move_line.py:1616),
    /// `@api.depends('date_maturity')`: the key the invoice sync uses to match
    /// the payment-term lines.
    pub async fn _compute_term_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            if line.get("display_type").await? == v!("payment_term") {
                let move_recs = line.recs("move_id").await?;
                // `line.move_id._origin.id`: `None` when there is no origin
                let move_id = match origin_or_self_id(&move_recs) {
                    Some(Id::Db(id)) => Value::Int(id),
                    Some(Id::New(new_id)) => new_id.to_value(),
                    None => Value::Null,
                };
                let date_maturity = to_date(&line.get("date_maturity").await?);
                let mut term_key = Object::new();
                term_key.insert("move_id".to_string(), move_id);
                term_key.insert(
                    "date_maturity".to_string(),
                    date_maturity.map(Value::Date).unwrap_or(Value::Null),
                );
                term_key.insert("discount_date".to_string(), line.get("discount_date").await?);
                line.set("term_key", Value::Object(term_key)).await?;
            } else {
                line.set("term_key", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_analytic_distribution(self)` (account_move_line.py:1628),
    /// `@api.depends('account_id', 'partner_id', 'product_id')`: distribute the
    /// analytic distribution of the record that created the line.
    pub async fn _compute_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `cache = {}` keyed by `frozendict` arguments; the port keeps
        // the insertion order and scans with Python equality (see helpers.rs).
        let mut cache: Vec<(Object, Value)> = Vec::new();
        for line in recs.iter() {
            let move_recs = line.recs("move_id").await?;
            if line.get("display_type").await? == v!("product") || !is_invoice(&move_recs, true).await? {
                // related_distribution = line._related_analytic_distribution()
                let related_distribution = match line.call("_related_analytic_distribution", &[], &Object::new()).await? {
                    Ret::Value(Value::Object(distribution)) => distribution,
                    _ => Object::new(),
                };
                // root_plans = self.env['account.analytic.account'].browse(
                //     list({int(account_id) for ids in related_distribution
                //           for account_id in ids.split(',') if account_id.strip()})
                // ).exists().root_plan_id
                let mut account_ids: Vec<i64> = Vec::new();
                for ids in related_distribution.keys() {
                    for account_id in ids.split(',') {
                        let account_id = account_id.trim();
                        if account_id.is_empty() {
                            continue;
                        }
                        // Python: `int(account_id)` raises ValueError
                        match account_id.parse::<i64>() {
                            Ok(id) => {
                                if !account_ids.contains(&id) {
                                    account_ids.push(id);
                                }
                            }
                            Err(_) => {
                                return Err(OdooError::internal(format!(
                                    "invalid literal for int() with base 10: '{account_id}'"
                                )));
                            }
                        }
                    }
                }
                let root_plans = recs
                    .model("account.analytic.account")
                    .browse(account_ids)
                    .exists()
                    .await?
                    .mapped_recs("root_plan_id")
                    .await?;

                // arguments = frozendict(line._get_analytic_distribution_arguments(root_plans))
                let arguments = match call_value(
                    line.call(
                        "_get_analytic_distribution_arguments",
                        &[ids_value(&root_plans)],
                        &Object::new(),
                    )
                    .await?,
                ) {
                    Value::Object(arguments) => arguments,
                    other => {
                        return Err(OdooError::internal(format!(
                            "_get_analytic_distribution_arguments must return a dict, got {}",
                            other.py_repr()
                        )));
                    }
                };
                // if arguments not in cache:
                //     cache[arguments] = self.env['account.analytic.distribution.model']
                //         ._get_distribution(arguments)
                if super::helpers::frozen_get(&cache, &arguments).is_none() {
                    let distribution = call_value(
                        recs.model("account.analytic.distribution.model")
                            .call("_get_distribution", &[Value::Object(arguments.clone())], &Object::new())
                            .await?,
                    );
                    cache.push((arguments.clone(), distribution));
                }
                let cached =
                    super::helpers::frozen_get(&cache, &arguments).cloned().unwrap_or(Value::Bool(false));
                // line.analytic_distribution = related_distribution | cache[arguments]
                //                            or line.analytic_distribution
                let mut merged: Object = related_distribution.clone();
                if let Value::Object(cached_distribution) = &cached {
                    for (key, value) in cached_distribution {
                        merged.insert(key.clone(), value.clone());
                    }
                }
                let distribution = if merged.is_empty() {
                    line.get("analytic_distribution").await?
                } else {
                    Value::Object(merged)
                };
                line.set("analytic_distribution", distribution).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_analytic_distribution_arguments(self, root_plans)`
    /// (account_move_line.py:1642): Get arguments to determine analytic
    /// distribution. This function aims to be overridden by partner submodules.
    ///
    /// :param root_plans: account.analytic.plan recordset — a recordset cannot
    ///   travel through a dynamic call, so it travels as the ids value (the RPC
    ///   convention; see the status file).
    /// :return: dict
    pub async fn _get_analytic_distribution_arguments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let root_plans: Value = p.get("root_plans", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let product = recs.recs("product_id").await?;
        let partner = recs.recs("partner_id").await?;
        let account = recs.recs("account_id").await?;
        let company = recs.recs("company_id").await?;
        // Python `.id` of an empty recordset is `None`
        let id_or_none = |m2o: &Records| -> OdooResult<Value> {
            Ok(match m2o.ids().first() {
                Some(id) => id.to_value(),
                None => Value::Null,
            })
        };
        let mut arguments = Object::new();
        arguments.insert("product_id".to_string(), id_or_none(&product)?);
        arguments.insert(
            "product_categ_id".to_string(),
            id_or_none(&product.recs("categ_id").await?)?,
        );
        arguments.insert("partner_id".to_string(), id_or_none(&partner)?);
        arguments.insert(
            "partner_category_id".to_string(),
            Value::from_vec(partner.recs("category_id").await?.ids().iter().filter_map(Id::as_i64)),
        );
        arguments.insert("account_prefix".to_string(), account.get("code").await?);
        arguments.insert("company_id".to_string(), id_or_none(&company)?);
        arguments.insert("related_root_plan_ids".to_string(), root_plans);
        Ok(Ret::Value(Value::Object(arguments)))
    }
}

method! {
    /// `_compute_payment_date(self)` (account_move_line.py:1661),
    /// `@api.depends('discount_date', 'date_maturity')`.
    pub async fn _compute_payment_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let today = date_today();
        for line in recs.iter() {
            // line.payment_date = line.discount_date
            //     if line.discount_date and date.today() <= line.discount_date
            //     else line.date_maturity
            let discount_date = to_date(&line.get("discount_date").await?);
            let payment_date = match discount_date {
                Some(discount_date) if today <= discount_date => Value::Date(discount_date),
                _ => line.get("date_maturity").await?,
            };
            line.set("payment_date", payment_date).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_exchange_move(self)` (account_move_line.py:1666),
    /// `@api.depends('matched_debit_ids', 'matched_credit_ids')`.
    pub async fn _compute_exchange_move(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            let matched = line
                .recs("matched_debit_ids")
                .await?
                .union_one(&line.recs("matched_credit_ids").await?)?;
            let exchange_moves = matched.mapped_recs("exchange_move_id").await?;
            line.set("exchange_move_ids", ids_value(&exchange_moves)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_payment_date(self, table)` (account_move_line.py:1670):
    /// the SQL expression of `payment_date` (`compute_sql=`; the port passes
    /// the table as a token, read back with `TableSQL::from_token`, and the
    /// field must declare `FieldDef::compute_sql("_compute_sql_payment_date")`
    /// — see the status file). The registered form answers the
    /// `[sql, params]` pair the field machinery expects.
    pub async fn _compute_sql_payment_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table_value: Value = p.get("table", Value::Null)?;
        p.done()?;
        let table = TableSQL::from_token(&table_value)?;
        let today = date_context_today(recs, None).await?;
        let sql = SQL::format(
            "CASE\n                WHEN %s IS NOT NULL AND %s <= %s THEN %s\n                ELSE %s\n            END",
            [
                SqlArg::Sql(table.get_field_sql("discount_date").await?),
                SqlArg::Value(Value::Date(today)),
                SqlArg::Sql(table.get_field_sql("discount_date").await?),
                SqlArg::Sql(table.get_field_sql("discount_date").await?),
                SqlArg::Sql(table.get_field_sql("date_maturity").await?),
            ],
        )?;
        let (sql, params) = sql.sql_tuple();
        Ok(Ret::Value(v!([sql, v!(params)])))
    }
}

method! {
    /// `_compute_reconciled_lines_ids(self)` (account_move_line.py:1682),
    /// `@api.depends('matched_debit_ids', 'matched_credit_ids')`: the lines
    /// this line is reconciled with, restricted to the readable ones (fields
    /// used by the Bankrec widget).
    pub async fn _compute_reconciled_lines_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // accessible_lines = set((self.matched_debit_ids.debit_move_id
        //                         + self.matched_credit_ids.credit_move_id)._filtered_access('read'))
        let all_counterparts = recs
            .mapped_recs("matched_debit_ids")
            .await?
            .mapped_recs("debit_move_id")
            .await?
            .concat_one(&recs.mapped_recs("matched_credit_ids").await?.mapped_recs("credit_move_id").await?)?;
        let accessible_ids: HashSet<Id> =
            all_counterparts.filtered_access("read").await?.ids().iter().cloned().collect();
        for line in recs.iter() {
            // line.reconciled_lines_ids = (line.matched_debit_ids.debit_move_id
            //                              + line.matched_credit_ids.credit_move_id)
            //     .filtered(accessible_lines.__contains__)
            let counterparts = line
                .recs("matched_debit_ids")
                .await?
                .mapped_recs("debit_move_id")
                .await?
                .concat_one(&line.recs("matched_credit_ids").await?.mapped_recs("credit_move_id").await?)?;
            let reconciled = counterparts.browse(
                counterparts
                    .ids()
                    .iter()
                    .filter(|id| accessible_ids.contains(id))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
            line.set("reconciled_lines_ids", ids_value(&reconciled)).await?;
            // line.first_reconciled_lines_id = line.reconciled_lines_ids[:1]
            let first = reconciled.slice(0, Some(1));
            line.set(
                "first_reconciled_lines_id",
                match first.ids().first() {
                    Some(id) => id.to_value(),
                    None => Value::Bool(false),
                },
            )
            .await?;
            // line.count_reconciled_lines = len(line.reconciled_lines_ids)
            line.set("count_reconciled_lines", Value::Int(reconciled.len() as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_reconciled_lines_excluding_exchange_diff_ids(self)`
    /// (account_move_line.py:1690),
    /// `@api.depends('reconciled_lines_ids', 'matched_debit_ids', 'matched_credit_ids')`.
    pub async fn _compute_reconciled_lines_excluding_exchange_diff_ids(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            // excluded_ids = (line.matched_debit_ids + line.matched_credit_ids)
            //     .exchange_move_id.line_ids
            let partials = line
                .recs("matched_debit_ids")
                .await?
                .concat_one(&line.recs("matched_credit_ids").await?)?;
            let excluded_ids = partials
                .mapped_recs("exchange_move_id")
                .await?
                .recs("line_ids")
                .await?;
            // line.sudo().reconciled_lines_excluding_exchange_diff_ids = line.reconciled_lines_ids - excluded_ids
            let reconciled = line.recs("reconciled_lines_ids").await?;
            let excluding = reconciled.difference(&excluded_ids)?;
            line.sudo(true)
                .set("reconciled_lines_excluding_exchange_diff_ids", ids_value(&excluding))
                .await?;
            // line.first_reconciled_lines_excluding_exchange_diff_id = ...[:1]
            let first = excluding.slice(0, Some(1));
            line.set(
                "first_reconciled_lines_excluding_exchange_diff_id",
                match first.ids().first() {
                    Some(id) => id.to_value(),
                    None => Value::Bool(false),
                },
            )
            .await?;
            // line.count_reconciled_lines_excluding_exchange_diff = len(...)
            line.set(
                "count_reconciled_lines_excluding_exchange_diff",
                Value::Int(excluding.len() as i64),
            )
            .await?;
        }
        Ok(Ret::None)
    }
}

/// The mutable slot of `parent_id_vals_to_lines` for a parent value (Python:
/// `defaultdict(list)` keyed by the parent value; the port keys by the id,
/// `None` standing for `False`).
fn parent_slot<'a>(map: &'a mut Vec<(Option<Id>, Vec<Id>)>, key: &Option<Id>) -> &'a mut Vec<Id> {
    if !map.iter().any(|(entry_key, _)| entry_key == key) {
        map.push((key.clone(), Vec::new()));
    }
    let index = map.iter().position(|(entry_key, _)| entry_key == key).expect("just inserted");
    &mut map[index].1
}

method! {
    /// `_compute_parent_id(self)` (account_move_line.py:1697): the
    /// section/subsection parenting of the lines, computed move per move.
    pub async fn _compute_parent_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut parent_id_vals_to_lines: Vec<(Option<Id>, Vec<Id>)> = Vec::new();

        // for move, lines in self.grouped('move_id').items():
        for (_key, (move_value, lines)) in recs.grouped_field("move_id").await? {
            let move_recs = recs.model("account.move").browse(super::helpers::ids_of_value(&move_value));
            if move_recs.is_empty() {
                parent_slot(&mut parent_id_vals_to_lines, &None).extend(lines.ids().iter().cloned());
                continue;
            }
            let mut last_section: Option<Id> = None;
            let mut last_sub: Option<Id> = None;
            for line in move_recs.recs("line_ids").await?.sorted(Some("sequence"), false).await?.iter() {
                let display_type = line.get("display_type").await?;
                let value = if display_type == v!("line_section") {
                    last_section = Some(line.id()?);
                    None
                } else if display_type == v!("line_subsection") {
                    last_sub = Some(line.id()?);
                    last_section.clone()
                } else if display_type == v!("line_note") || display_type == v!("product") {
                    last_sub.clone().or(last_section.clone())
                } else {
                    None
                };
                parent_slot(&mut parent_id_vals_to_lines, &value).push(line.id()?);
            }
        }

        // for val, record_ids in parent_id_vals_to_lines.items():
        //     # We don't want to update parent_id of lines outside of the current
        //     # recordset (self) as it would trigger unwanted recompute recursion
        //     # on records outside the protected compute batch.
        //     (self.browse(record_ids) & self).parent_id = val
        for (val, record_ids) in parent_id_vals_to_lines {
            let browsed = recs.browse(record_ids);
            let target = browsed.intersect(recs)?;
            let value = match val {
                Some(id) => id.to_value(),
                None => Value::Bool(false),
            };
            target.set("parent_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_no_followup(self)` (account_move_line.py:1725),
    /// `@api.depends('journal_id.type')`.
    pub async fn _compute_no_followup(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for aml in recs.iter() {
            let no_followup = aml.recs("journal_id").await?.get("type").await? == v!("general");
            aml.set("no_followup", no_followup).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_no_followup(self)` (account_move_line.py:1729): If one line
    /// of an invoice gets excluded from or included in the follow up report,
    /// we want all payable/receivable lines of that invoice to do the same.
    pub async fn _inverse_no_followup(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for aml in recs.iter() {
            let move_recs = aml.recs("move_id").await?;
            if is_invoice(&move_recs, false).await? {
                let no_followup = aml.get("no_followup").await?;
                move_recs.set("no_followup", no_followup).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_payment_date(self, operator, value)` (account_move_line.py:1737):
    /// the domain of the `payment_date` search (`search=` of the field).
    /// FIXME this is not in line with the compute method! (it could be removed)
    pub async fn _search_payment_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // if operator == 'in':
        //     # recursive call with operator '='
        //     return Domain.OR(self._search_payment_date('=', v) for v in value)
        if operator == "in" {
            let mut branches: Vec<Domain> = Vec::new();
            for item in value.as_slice().unwrap_or_default() {
                let ret = recs
                    .call("_search_payment_date", &[v!("="), item.clone()], &Object::new())
                    .await?;
                let legacy = super::helpers::ret_value(ret, "_search_payment_date")?;
                branches.push(Domain::new(&legacy)?);
            }
            let domain = Domain::or_all(branches);
            return Ok(Ret::Value(Value::from_vec(domain.iter_legacy())));
        }
        // if operator in Domain.NEGATIVE_OPERATORS:
        //     return NotImplemented
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            // Python returns `NotImplemented`, which the field machinery
            // rejects (a `TypeError` shape of failure); the port raises the
            // equivalent internal error (see the status file).
            return Err(OdooError::internal(format!(
                "_search_payment_date does not support negative operator {operator:?} (Python returns NotImplemented)"
            )));
        }
        // if operator == '=': operator = '<='
        let operator = if operator == "=" { "<=".to_string() } else { operator };
        let today = date_today().to_string();
        let leaf = |field: &str, operator: &str, value: &Value| -> Value {
            Value::from_vec([Value::from(field), Value::from(operator), value.clone()])
        };
        // return [
        //         '|', '|',
        //         '&', ('discount_date', '>=', str(date.today())), ('discount_date', operator, value),
        //         '&', ('discount_date', '<', str(date.today())), ('date_maturity', operator, value),
        //         '&', ('discount_date', '=', False), ('date_maturity', operator, value),
        //     ]
        Ok(Ret::Value(Value::from_vec([
            v!("|"),
            v!("|"),
            v!("&"),
            leaf("discount_date", ">=", &Value::from(today.as_str())),
            leaf("discount_date", &operator, &value),
            v!("&"),
            leaf("discount_date", "<", &Value::from(today.as_str())),
            leaf("date_maturity", &operator, &value),
            v!("&"),
            leaf("discount_date", "=", &Value::Bool(false)),
            leaf("date_maturity", &operator, &value),
        ])))
    }
}
