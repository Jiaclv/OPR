//! The journal-entry computes of `AccountMoveLine`
//! (`odoo/addons/account/models/account_move_line.py` lines 622-826): the
//! display type, partner, currency, name, label, account, storno state,
//! balance, debit/credit, currency rate, amount in currency, quantity and
//! sequence.

use std::collections::HashMap;

use chrono::NaiveDate;

use odoo::prelude::*;

use odoo_orm::domains::Domain;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{
    call_recs, call_value, ids_list_value_of, is_invoice, is_purchase_document, is_sale_document,
    m2o_id_value, rec_ids_value,
};

// ---------------------------------------------------------------------------
// COMPUTE METHODS (account_move_line.py:622-893).
// ---------------------------------------------------------------------------

method! {
    /// `_compute_display_type(self)` (account_move_line.py:622),
    /// `@api.depends('move_id')`.
    pub async fn _compute_display_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let account_cache = recs.class().get_field("account_id")?.clone();
        let tax_line_cache = recs.class().get_field("tax_line_id")?.clone();

        for line in recs
            .filtered(|l| {
                Box::pin(async move { Ok(!l.get("display_type").await?.is_truthy()) })
            })
            .await?
            .iter()
        {
            // avoid cyclic dependencies with _compute_account_id
            let account_set = recs.env().cache().contains(&line, &account_cache).await?;
            let tax_set = recs.env().cache().contains(&line, &tax_line_cache).await?;
            let mv = line.recs("move_id").await?;
            let display_type = if is_invoice(&mv, false).await? {
                if tax_set && !line.recs("tax_line_id").await?.is_empty() {
                    v!("tax")
                } else {
                    let account_type = line.recs("account_id").await?.get("account_type").await?;
                    if account_set
                        && (account_type == v!("asset_receivable")
                            || account_type == v!("liability_payable"))
                    {
                        v!("payment_term")
                    } else {
                        v!("product")
                    }
                }
            } else {
                v!("product")
            };
            line.set("display_type", display_type).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_partner_id(self)` (account_move_line.py:638).
    ///
    /// Do not depend on `move_id.partner_id`, the inverse is taking care of that.
    pub async fn _compute_partner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let commercial_partner = line
                .recs("move_id")
                .await?
                .recs("partner_id")
                .await?
                .recs("commercial_partner_id")
                .await?;
            line.set("partner_id", m2o_id_value(&commercial_partner)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_currency_id(self)` (account_move_line.py:642),
    /// `@api.depends('move_id.currency_id')`.
    pub async fn _compute_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            if line.get("display_type").await? == v!("cogs") {
                line.set("currency_id", line.get("company_currency_id").await?).await?;
            } else if is_invoice(&line.recs("move_id").await?, true).await? {
                line.set("currency_id", line.recs("move_id").await?.get("currency_id").await?).await?;
            } else {
                let currency_id = line.get("currency_id").await?;
                if !currency_id.is_truthy() {
                    line.set("currency_id", line.recs("company_id").await?.get("currency_id").await?).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_name(self)` (account_move_line.py:652),
    /// `@api.depends('product_id', 'move_id.ref', 'move_id.payment_reference')`.
    pub async fn _compute_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;

        // Python: `term_by_move = (self.move_id.line_ids | self)
        //          .filtered(lambda l: l.display_type == 'payment_term')
        //          .sorted(lambda l: l.date_maturity or date.max)
        //          .grouped('move_id')`
        let mut term_by_move: HashMap<Vec<Id>, Vec<Id>> = HashMap::new();
        let all_term_lines = recs
            .mapped_recs("move_id")
            .await?
            .recs("line_ids")
            .await?
            .union_one(recs)?;
        let term_lines = all_term_lines
            .filtered(|l| {
                Box::pin(async move { Ok(l.get("display_type").await? == v!("payment_term")) })
            })
            .await?;
        let sorted_term_lines = term_lines
            .sorted_by(
                |l| {
                    Box::pin(async move {
                        let date_maturity = l.get("date_maturity").await?;
                        if date_maturity.is_truthy() {
                            Ok(date_maturity)
                        } else {
                            Ok(Value::from(NaiveDate::MAX))
                        }
                    })
                },
                false,
            )
            .await?;
        for term_line in sorted_term_lines.iter() {
            let move_key = term_line.recs("move_id").await?;
            term_by_move
                .entry(move_key.ids().to_vec())
                .or_default()
                .extend(term_line.ids().iter().cloned());
        }

        for line in recs
            .filtered(|l| {
                Box::pin(async move {
                    // `l.move_id.inalterable_hash is False` — the port compares
                    // against the `False` value, like the Python identity check.
                    Ok(matches!(
                        l.recs("move_id").await?.get("inalterable_hash").await?,
                        Value::Bool(false)
                    ))
                })
            })
            .await?
            .iter()
        {
            let mv = line.recs("move_id").await?;
            if line.get("display_type").await? == v!("payment_term") {
                let move_key = mv.ids().to_vec();
                let term_line_ids = term_by_move
                    .get(&move_key)
                    .cloned()
                    .unwrap_or_default();
                let term_lines = recs.browse(term_line_ids);
                let n_terms = mv
                    .recs("invoice_payment_term_id")
                    .await?
                    .recs("line_ids")
                    .await?
                    .len() as i64;
                let payment_reference = mv.get("payment_reference").await?;
                let reference = mv.get("ref").await?;
                let mut name = if payment_reference.is_truthy()
                    && reference.is_truthy()
                    && payment_reference != reference
                {
                    Value::from(format!(
                        "{} - {}",
                        reference.to_string(),
                        payment_reference.to_string()
                    ))
                } else if payment_reference.is_truthy() {
                    payment_reference.clone()
                } else if is_purchase_document(&mv, true).await? && reference.is_truthy() {
                    reference.clone()
                } else {
                    Value::Bool(false)
                };

                if n_terms > 1 {
                    // `index = term_lines._ids.index(line.id) if line in term_lines else len(term_lines)`
                    let line_id = line.id()?;
                    let index = if term_lines.contains(&line)? {
                        term_lines
                            .ids()
                            .iter()
                            .position(|id| id == &line_id)
                            .map(|position| position as i64)
                            .unwrap_or_else(|| term_lines.len() as i64)
                    } else {
                        term_lines.len() as i64
                    };
                    // Python: `_('%(name)s installment #%(number)s', name=..., number=...).lstrip()`
                    let name_text = if name.is_truthy() { name.to_string() } else { String::new() };
                    name = Value::from(format!("{name_text} installment #{}", index + 1).trim_start().to_string());
                }
                if name.is_truthy() {
                    line.set("name", name).await?;
                }
            }
            let display_type = line.get("display_type").await?;
            if !line.recs("product_id").await?.is_empty()
                || display_type == v!("line_section")
                || display_type == v!("line_subsection")
                || display_type == v!("line_note")
            {
                continue;
            }

            let origin = line.origin();
            let origin_name = origin.get("name").await?;
            let origin_get_name = get_name(&origin).await?;
            if !line.get("name").await?.is_truthy()
                || origin.ids().is_empty()
                || origin_name == origin_get_name
                || (!line.recs("product_id").await?.is_empty()
                    && line.recs("product_id").await? != origin.recs("product_id").await?)
            {
                let name = get_name(&line).await?;
                line.set("name", name).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The `get_name(line)` closure of `_compute_name` (account_move_line.py:654):
/// the product's sale/purchase description, per the journal type.
async fn get_name(line: &Records) -> OdooResult<Value> {
    let mv = line.recs("move_id").await?;
    let mut values: Vec<Value> = Vec::new();
    let lang = call_value(mv.call("_get_lang", &[], &Object::new()).await?);
    let product = if lang.is_truthy() {
        line.recs("product_id").await?.with_context(vals! {"lang": lang})
    } else {
        line.recs("product_id").await?
    };
    if product.is_empty() {
        return Ok(Value::Bool(false));
    }

    let journal_type = line.recs("journal_id").await?.get("type").await?;
    if journal_type == v!("sale") {
        let description_sale = product.get("description_sale").await?;
        if description_sale.is_truthy() {
            values.push(description_sale);
        }
    } else if journal_type == v!("purchase") {
        let description_purchase = product.get("description_purchase").await?;
        if description_purchase.is_truthy() {
            values.push(description_purchase);
        }
    }
    if values.is_empty() {
        Ok(Value::Bool(false))
    } else {
        // Python: `'\n'.join(values)`
        Ok(Value::from(
            values
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }
}

method! {
    /// `_compute_label(self)` (account_move_line.py:697),
    /// `@api.depends_context("display_default_code")`,
    /// `@api.depends("product_id", "name")`.
    pub async fn _compute_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let display_default_code = recs
            .env()
            .context()
            .get("display_default_code")
            .cloned()
            .unwrap_or(Value::Bool(true));
        for line in recs.iter() {
            if line.recs("product_id").await?.is_empty() {
                line.set("label", line.get("name").await?).await?;
                continue;
            }

            let lang = call_value(
                line.recs("move_id")
                    .await?
                    .call("_get_lang", &[], &Object::new())
                    .await?,
            );
            let product_with_context = line
                .recs("product_id")
                .await?
                .with_context(vals! {"lang": lang.clone(), "display_default_code": display_default_code.clone()});
            let product_display_name = product_with_context.get("display_name").await?;
            let name = line.get("name").await?;
            if !name.is_truthy() {
                line.set("label", product_display_name).await?;
            } else {
                // Python: `line.name.splitlines()[0]` — the first line of the text
                let first_line = name
                    .as_str()
                    .and_then(|text| text.lines().next())
                    .map(str::to_string)
                    .unwrap_or_default();
                if Some(first_line.as_str()) == product_display_name.as_str() {
                    // If description already holds the product name, use it as label
                    line.set("label", name).await?;
                } else {
                    line.set(
                        "label",
                        Value::from(format!(
                            "{}\n{}",
                            product_display_name.to_string(),
                            name.to_string()
                        )),
                    )
                    .await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_label(self)` (account_move_line.py:715).
    pub async fn _inverse_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let product = line.recs("product_id").await?;
            let label = line.get("label").await?;
            if !product.is_empty() && label.is_truthy() {
                let lang = call_value(
                    line.recs("move_id")
                        .await?
                        .call("_get_lang", &[], &Object::new())
                        .await?,
                );
                let lang_line = line.with_context(vals! {"lang": lang});
                // Python: `lang_line.label.removeprefix(
                //              lang_line.product_id.display_name).removeprefix("\n")`
                let product_display_name = lang_line.recs("product_id").await?.get("display_name").await?;
                let mut name = label.to_string();
                let prefix = product_display_name.to_string();
                if let Some(stripped) = name.strip_prefix(&prefix) {
                    name = stripped.to_string();
                }
                if let Some(stripped) = name.strip_prefix("\n") {
                    name = stripped.to_string();
                }
                line.set("name", Value::from(name)).await?;
            } else {
                line.set("name", label).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_account_id(self)` (account_move_line.py:725).
    pub async fn _compute_account_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;

        let term_lines = recs
            .filtered(|line| {
                Box::pin(async move {
                    Ok(line.get("display_type").await? == v!("payment_term"))
                })
            })
            .await?;
        if !term_lines.is_empty() {
            let moves = term_lines.mapped_recs("move_id").await?;
            let cr = recs.env().cr();
            cr.execute_named(
                r#"
                WITH previous AS (
                    SELECT DISTINCT ON (line.move_id)
                           'account.move' AS model,
                           line.move_id AS id,
                           NULL AS account_type,
                           line.account_id AS account_id
                      FROM account_move_line line
                     WHERE line.move_id = ANY(%(move_ids)s)
                       AND line.display_type = 'payment_term'
                       AND line.id != ANY(%(current_ids)s)
                ),
                fallback AS (
                    SELECT DISTINCT ON (account_companies.res_company_id, account.account_type)
                           'res.company' AS model,
                           account_companies.res_company_id AS id,
                           account.account_type AS account_type,
                           account.id AS account_id
                      FROM account_account account
                      JOIN account_account_res_company_rel account_companies
                           ON account_companies.account_account_id = account.id
                     WHERE account_companies.res_company_id = ANY(%(company_ids)s)
                       AND account.account_type IN ('asset_receivable', 'liability_payable')
                       AND account.active IS TRUE
                )
                SELECT * FROM previous
                UNION ALL
                SELECT * FROM fallback
            "#,
                &vals! {
                    "company_ids": Value::from_vec(ids_list_value_of(&moves.mapped_recs("company_id").await?)),
                    "move_ids": Value::from_vec(ids_list_value_of(&moves)),
                    "partners": Value::from_vec(
                        moves
                            .mapped_recs("commercial_partner_id")
                            .await?
                            .ids()
                            .iter()
                            .filter_map(|id| id.as_i64().map(|pid| Value::from(format!("res.partner,{pid}"))))
                            .collect::<Vec<_>>(),
                    ),
                    "current_ids": Value::from_vec(ids_list_value_of(&term_lines)),
                },
            )
            .await?;
            // Python: `accounts = {(model, id, account_type): account_id
            //           for model, id, account_type, account_id in self.env.cr.fetchall()}`
            let mut accounts: HashMap<(String, i64, Option<String>), Option<i64>> =
                HashMap::new();
            for row in cr.fetchall().await? {
                let model = row
                    .first()
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let id = row
                    .get(1)
                    .and_then(Value::as_i64)
                    .ok_or_else(|| OdooError::internal("the account query did not return an id"))?;
                let account_type = row.get(2).and_then(Value::as_str).map(str::to_string);
                let account_id = row.get(3).and_then(Value::as_i64);
                accounts.insert((model, id, account_type), account_id);
            }
            for line in term_lines.iter() {
                let mv = line.recs("move_id").await?;
                let account_type = if is_sale_document(&mv, true).await? {
                    "asset_receivable"
                } else {
                    "liability_payable"
                };
                let move_id = mv
                    .ids()
                    .first()
                    .and_then(Id::as_i64)
                    .ok_or_else(|| OdooError::internal("the move of a payment term line is not saved"))?;
                let prop_name = if account_type == "asset_receivable" {
                    "property_account_receivable_id"
                } else {
                    "property_account_payable_id"
                };
                let move_with_company = mv.with_company(&mv.recs("company_id").await?).await?;
                let mut account_id = accounts
                    .get(&("account.move".to_string(), move_id, None))
                    .copied()
                    .flatten();
                if account_id.is_none() {
                    account_id = move_with_company
                        .recs("commercial_partner_id")
                        .await?
                        .get(prop_name)
                        .await?
                        .to_i64();
                }
                if account_id.is_none() {
                    account_id = move_with_company
                        .recs("company_id")
                        .await?
                        .recs("partner_id")
                        .await?
                        .get(prop_name)
                        .await?
                        .to_i64();
                }
                if account_id.is_none() {
                    let company_id = mv
                        .recs("company_id")
                        .await?
                        .ids()
                        .first()
                        .and_then(Id::as_i64)
                        .unwrap_or(0);
                    account_id = accounts
                        .get(&("res.company".to_string(), company_id, Some(account_type.to_string())))
                        .copied()
                        .flatten();
                }
                let fiscal_position = mv.recs("fiscal_position_id").await?;
                if !fiscal_position.is_empty() {
                    let account = recs.model("account.account").browse(
                        account_id.into_iter().map(Id::Db).collect::<Vec<_>>(),
                    );
                    let mapped = call_recs(
                        fiscal_position
                            .call("map_account", &[rec_ids_value(&account)?], &Object::new())
                            .await?,
                        &recs.model("account.account"),
                    );
                    account_id = mapped.ids().first().and_then(Id::as_i64);
                }
                line.set(
                    "account_id",
                    account_id.map(Value::Int).unwrap_or(Value::Bool(false)),
                )
                .await?;
            }
        }

        let product_lines = recs
            .filtered(|line| {
                Box::pin(async move {
                    Ok(line.get("display_type").await? == v!("product")
                        && is_invoice(&line.recs("move_id").await?, true).await?)
                })
            })
            .await?;
        for line in product_lines.iter() {
            if !line.recs("product_id").await?.is_empty() {
                let mv = line.recs("move_id").await?;
                let fiscal_position = mv.recs("fiscal_position_id").await?;
                let with_company = line.with_company(&line.recs("company_id").await?).await?;
                let accounts = call_recs(
                    with_company
                        .recs("product_id")
                        .await?
                        .recs("product_tmpl_id")
                        .await?
                        .call(
                            "get_product_accounts",
                            &[],
                            &vals! {"fiscal_pos": rec_ids_value(&fiscal_position)?},
                        )
                        .await?,
                    &recs.model("product.template"),
                );
                if is_sale_document(&mv, true).await? {
                    let income = accounts.get("income").await?;
                    if income.is_truthy() {
                        line.set("account_id", income).await?;
                    }
                } else if is_purchase_document(&mv, true).await? {
                    let expense = accounts.get("expense").await?;
                    if expense.is_truthy() {
                        line.set("account_id", expense).await?;
                    }
                    let stock_valuation = accounts.get("stock_valuation").await?;
                    if stock_valuation.is_truthy()
                        && call_value(
                            line.call("_use_inventory_valuation", &[], &Object::new()).await?,
                        )
                        .is_truthy()
                    {
                        line.set("account_id", stock_valuation).await?;
                    }
                }
            }
        }
        for line in recs.iter() {
            let display_type = line.get("display_type").await?;
            if line.recs("account_id").await?.is_empty()
                && display_type != v!("line_section")
                && display_type != v!("line_subsection")
                && display_type != v!("line_note")
            {
                let mv = line.recs("move_id").await?;
                let move_lines = mv.recs("line_ids").await?;
                let line_display_type = display_type.clone();
                // Python: `line.move_id.line_ids.filtered(
                //              lambda l: l.account_id and l.display_type == line.display_type)[-2:].account_id`
                let mut previous_two = move_lines
                    .filtered(|l| {
                        let line_display_type = line_display_type.clone();
                        Box::pin(async move {
                            Ok(!l.recs("account_id").await?.is_empty()
                                && l.get("display_type").await? == line_display_type)
                        })
                    })
                    .await?;
                if previous_two.len() > 2 {
                    previous_two = previous_two.slice(previous_two.len() - 2, None);
                }
                let previous_two_accounts = previous_two.mapped_recs("account_id").await?;
                if previous_two_accounts.len() == 1 && move_lines.len() > 2 {
                    line.set("account_id", m2o_id_value(&previous_two_accounts)).await?;
                } else {
                    let base_account = mv
                        .recs("journal_id")
                        .await?
                        .recs("default_account_id")
                        .await?;
                    let fiscal_position = mv.recs("fiscal_position_id").await?;
                    let mapped = call_recs(
                        fiscal_position
                            .call("map_account", &[rec_ids_value(&base_account)?], &Object::new())
                            .await?,
                        &recs.model("account.account"),
                    );
                    line.set("account_id", m2o_id_value(&mapped)).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_account_id(self, operator, value)` (account_move_line.py:803).
    ///
    /// Search method that can be a drop-in replacement for searching on `account_id`.
    /// Resolves the domain and inlines the resulting ids to yield better final queries
    /// and avoids joining on the `account.account` model.
    /// This should be a net positive on average, under the assertion that the cardinality of
    /// `account.account` doesn't grow too large. (e.g. <10k rows)
    pub async fn _search_account_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut operator: String = p.get("operator", String::new())?;
        let mut value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if (operator == "in"
            || operator == "not in"
            || operator == "any"
            || operator == "not any")
            && value.as_slice().is_none()
        {
            if operator == "any" || operator == "not any" {
                operator = if operator == "any" { "in".to_string() } else { "not in".to_string() };
            }

            // Python: `isinstance(value, (Query, SQL))` cannot happen in the
            // port: a dynamic value carries no `Query`/`SQL` object (they are
            // rendered to strings before crossing a call boundary); the branch
            // is unreachable.
            //
            // Python: `else: # isinstance(value, Domain) is True` — a
            // domain-shaped value. sudo reason: ignore ir.rules, `account_id`
            // is with `bypass_search_access=True`.
            let domain = Domain::new(&value)?;
            let query = recs
                .model("account.account")
                .sudo(true)
                ._search(&domain, 0, None, None, true, false)
                .await?;
            let ids = query.get_result_ids().await?;
            value = Value::from_vec(ids.into_iter().map(Value::Int).collect::<Vec<_>>());
        }

        Ok(Ret::Value(Value::from_vec(vec![
            Value::from("account_id"),
            Value::from(operator.as_str()),
            value,
        ])))
    }
}

method! {
    /// `_compute_is_storno(self)` (account_move_line.py:829),
    /// `@api.depends('move_id.is_storno', 'display_type', 'price_unit', 'quantity')`.
    pub async fn _compute_is_storno(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let account_storno = line.recs("company_id").await?.get("account_storno").await?;
            if !account_storno.is_truthy() {
                continue;
            }
            let mv = line.recs("move_id").await?;
            let move_is_storno = mv.get("is_storno").await?;
            let move_type = line.get("move_type").await?;
            // Python: `(line.is_storno or line.move_id.is_storno)
            //          and line.move_type not in ('in_invoice', 'out_invoice')`
            let line_is_storno = line.get("is_storno").await?.is_truthy();
            let is_storno = (line_is_storno || move_is_storno.is_truthy())
                && move_type != v!("in_invoice")
                && move_type != v!("out_invoice");
            line.set("is_storno", Value::from(is_storno)).await?;

            // For invoice lines, we want to set is_storno based on the sign of the line if the
            // entire move is not storno (not refund)
            // This allows setting is_storno to true or false depending on quantity and price_unit
            let quantity = line.get("quantity").await?.as_f64().unwrap_or(0.0);
            let price_unit = line.get("price_unit").await?.as_f64().unwrap_or(0.0);
            if !move_is_storno.is_truthy()
                && is_invoice(&mv, true).await?
                && line.get("display_type").await? == v!("product")
                && quantity * price_unit != 0.0
            {
                line.set("is_storno", Value::from(quantity * price_unit < 0.0)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_balance(self)` (account_move_line.py:841),
    /// `@api.depends('move_id')`.
    pub async fn _compute_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let display_type = line.get("display_type").await?;
            if display_type == v!("line_section")
                || display_type == v!("line_subsection")
                || display_type == v!("line_note")
            {
                line.set("balance", Value::Bool(false)).await?;
            } else if !is_invoice(&line.recs("move_id").await?, true).await? {
                // Only act as a default value when none of balance/debit/credit is specified
                // balance is always the written field because of `_sanitize_vals`.
                // Virtual record holds just the differences coming from the onchange
                // so we need to recover balance of stored lines to calculate correctly the
                // new line balance.
                // Python: `active_line_ids = [lid for lid in self.env.context.get('line_ids', [])
                //                             if isinstance(lid, int)]`
                let active_line_ids: Vec<Id> = recs
                    .env()
                    .context()
                    .get("line_ids")
                    .cloned()
                    .unwrap_or(Value::Bool(false))
                    .as_slice()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_i64)
                            .map(Id::Db)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let existing_lines = recs.model("account.move.line").browse(active_line_ids);
                let mv = line.recs("move_id").await?;
                let move_lines = mv.recs("line_ids").await?;
                let outdated_lines = move_lines.origin();
                let new_lines = move_lines.difference(&line)?;
                // Python: `-sum((existing_lines - outdated_lines + new_lines).mapped('balance'))`
                let balances = existing_lines
                    .difference(&outdated_lines)?
                    .concat_one(&new_lines)?
                    .mapped("balance")
                    .await?;
                let sum: f64 = balances.iter().filter_map(Value::as_f64).sum();
                line.set("balance", Value::from(-sum)).await?;
            } else {
                line.set("balance", Value::from(0)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_debit_credit(self)` (account_move_line.py:860),
    /// `@api.depends('balance')`.
    pub async fn _compute_debit_credit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let is_storno = line.get("is_storno").await?.is_truthy();
            let balance = line.get("balance").await?.as_f64().unwrap_or(0.0);
            let (debit, credit) = debit_credit_of(balance, is_storno);
            line.set("debit", Value::from(debit)).await?;
            line.set("credit", Value::from(credit)).await?;
        }
        Ok(Ret::None)
    }
}

/// The body of `_compute_debit_credit` (account_move_line.py:862-867): the
/// debit/credit pair of a balance, per the storno mode.
pub(crate) fn debit_credit_of(balance: f64, is_storno: bool) -> (f64, f64) {
    if !is_storno {
        (
            if balance > 0.0 { balance } else { 0.0 },
            if balance < 0.0 { -balance } else { 0.0 },
        )
    } else {
        (
            if balance < 0.0 { balance } else { 0.0 },
            if balance > 0.0 { -balance } else { 0.0 },
        )
    }
}

method! {
    /// `_compute_currency_rate(self)` (account_move_line.py:870),
    /// `@api.depends('currency_id', 'company_id', 'move_id.invoice_currency_rate', 'move_id.date')`.
    pub async fn _compute_currency_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            if line.get("display_type").await? == v!("cogs") {
                line.set("currency_rate", Value::from(1.0)).await?;
            } else {
                let mv = line.recs("move_id").await?;
                if is_invoice(&mv, true).await? {
                    let invoice_currency_rate = mv.get("invoice_currency_rate").await?;
                    line.set(
                        "currency_rate",
                        if invoice_currency_rate.is_truthy() {
                            invoice_currency_rate
                        } else {
                            Value::from(1.0)
                        },
                    )
                    .await?;
                } else if !line.recs("currency_id").await?.is_empty() {
                    // Python: `fields.Date.context_today(line)` — the date is the last
                    // resort, after `move.invoice_date` and `move.date`.
                    let invoice_date = mv.get("invoice_date").await?;
                    let date = mv.get("date").await?;
                    let conversion_date = if invoice_date.is_truthy() {
                        invoice_date
                    } else if date.is_truthy() {
                        date
                    } else {
                        Value::from(date_context_today(&line, None).await?)
                    };
                    let rate = call_value(
                        recs.model("res.currency")
                            .call(
                                "_get_conversion_rate",
                                &[],
                                &vals! {
                                    "from_currency": rec_ids_value(&line.recs("company_currency_id").await?)?,
                                    "to_currency": rec_ids_value(&line.recs("currency_id").await?)?,
                                    "company": rec_ids_value(&line.recs("company_id").await?)?,
                                    "date": conversion_date,
                                },
                            )
                            .await?,
                    );
                    line.set("currency_rate", rate).await?;
                } else {
                    line.set("currency_rate", Value::from(1)).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_same_currency(self)` (account_move_line.py:887),
    /// `@api.depends('currency_id', 'company_currency_id')`.
    pub async fn _compute_same_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let is_same_currency = line.recs("currency_id").await? == line.recs("company_currency_id").await?;
            line.set("is_same_currency", Value::from(is_same_currency)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_amount_currency(self)` (account_move_line.py:892),
    /// `@api.depends('currency_rate', 'balance')`.
    pub async fn _compute_amount_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            if matches!(line.get("amount_currency").await?, Value::Bool(false)) {
                let balance = line.get("balance").await?.as_f64().unwrap_or(0.0);
                let currency_rate = line.get("currency_rate").await?.as_f64().unwrap_or(0.0);
                // Python: `line.currency_id.round(line.balance * line.currency_rate)`
                let rounded = call_value(
                    line.recs("currency_id")
                        .await?
                        .call("round", &[Value::from(balance * currency_rate)], &Object::new())
                        .await?,
                );
                line.set("amount_currency", rounded).await?;
            }
            if line.recs("currency_id").await? == line.recs("company_id").await?.recs("currency_id").await?
                && !is_invoice(&line.recs("move_id").await?, true).await?
            {
                line.set("amount_currency", line.get("balance").await?).await?;
            }
        }
        Ok(Ret::None)
    }
}
