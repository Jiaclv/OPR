//! The `@api.constrains` validations of `account_tax.py` — `_constrains_name`,
//! `validate_tax_group_id`, `_check_default_taxes` (lines 219-260) and
//! `_check_repartition_lines`, `_validate_repartition_lines`,
//! `_check_children_scope`, `_check_company_consistency` (lines 522-596).

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;

method! {
    /// `_constrains_name()` —
    /// `@api.constrains('company_id', 'name', 'type_tax_use', 'tax_scope',
    /// 'country_id')` (account_tax.py:219): a tax name is unique per company,
    /// type, scope and country.
    pub async fn _constrains_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ids = recs.ids().iter().filter_map(Id::as_i64).map(Id::Db).collect::<Vec<_>>();
        for chunk in super::split_every(100, ids) {
            let taxes = recs.browse(chunk);
            let mut domains = Vec::new();
            for tax in taxes.iter() {
                let type_tax_use = tax.get("type_tax_use").await?;
                if type_tax_use != v!("none") {
                    let company = tax.recs("company_id").await?;
                    let root = company.recs("root_id").await?;
                    let country = tax.recs("country_id").await?;
                    domains.push(Domain::and_all([
                        Domain::condition("company_id", "child_of", super::single_id_value(&root)),
                        Domain::condition("name", "=", tax.get("name").await?),
                        Domain::condition("type_tax_use", "=", type_tax_use.clone()),
                        Domain::condition("tax_scope", "=", tax.get("tax_scope").await?),
                        Domain::condition("country_id", "=", super::single_id_value(&country)),
                        Domain::condition("id", "!=", tax.id()?.to_value()),
                    ]));
                }
            }
            let domain = Domain::or_all(domains);
            let duplicates = recs
                .sudo(true)
                .search(&Value::from_vec(domain.iter_legacy()), 0, None, None)
                .await?;
            if !duplicates.is_empty() {
                let mut lines = Vec::new();
                for duplicate in duplicates.iter() {
                    let name = duplicate.get("name").await?.to_string();
                    let company = duplicate.recs("company_id").await?.get("name").await?.to_string();
                    lines.push(format!("- {name} in {company}"));
                }
                return Err(OdooError::validation(format!(
                    "Tax names must be unique!\n{}",
                    lines.join("\n")
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `validate_tax_group_id()` — `@api.constrains('tax_group_id')`
    /// (account_tax.py:248).
    pub async fn validate_tax_group_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let group_country = record.recs("tax_group_id").await?.recs("country_id").await?;
            if !group_country.is_empty() && group_country != record.recs("country_id").await? {
                return Err(OdooError::validation(
                    "The tax group must have the same country_id as the tax using it.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_default_taxes()` — `@api.constrains('type_tax_use',
    /// 'company_id')` (account_tax.py:254).
    pub async fn _check_default_taxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let company = tax.recs("company_id").await?;
            let type_tax_use = tax.get("type_tax_use").await?;
            if company.recs("account_sale_tax_id").await? == tax && type_tax_use != v!("sale") {
                return Err(OdooError::validation("Default Sale Tax must be a tax with 'Sales' type."));
            }
            if company.recs("account_purchase_tax_id").await? == tax && type_tax_use != v!("purchase") {
                return Err(OdooError::validation("Default Purchase Tax must be a tax with 'Purchases' type."));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_repartition_lines(lines)`: the distribution ``lines`` contains
    /// exactly one line for the base (account_tax.py:522).
    pub async fn _check_repartition_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let lines_value: Value = p.get("lines", Value::Null)?;
        p.done()?;
        check_repartition_lines(recs, &lines_value).await
    }
}

/// The body of `_check_repartition_lines`, also used by
/// `_validate_repartition_lines` (which passes browsed recordsets).
async fn check_repartition_lines(recs: &Records, lines_value: &Value) -> OdooResult<Ret> {
    recs.ensure_one()?;
    let lines = recs
        .model("account.tax.repartition.line")
        .browse(super::ids_of_value(lines_value));
    let base_line = lines
        .filtered(|line| {
            Box::pin(async move { Ok(line.get("repartition_type").await? == v!("base")) })
        })
        .await?;
    if base_line.len() != 1 {
        return Err(OdooError::validation(
            "Invoice and credit note distribution should each contain exactly one line for the base.",
        ));
    }
    Ok(Ret::None)
}

method! {
    /// `_validate_repartition_lines()` — `@api.constrains(
    /// 'invoice_repartition_line_ids', 'refund_repartition_line_ids',
    /// 'repartition_line_ids')` (account_tax.py:529).
    pub async fn _validate_repartition_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            // if the tax is an aggregation of its sub-taxes (group) it can have no repartition lines
            if record.get("amount_type").await? == v!("group")
                && record.recs("invoice_repartition_line_ids").await?.is_empty()
                && record.recs("refund_repartition_line_ids").await?.is_empty()
            {
                continue;
            }
            let invoice_repartition_line_ids = sorted_repartition_lines(
                &record.recs("invoice_repartition_line_ids").await?,
            )
            .await?;
            let refund_repartition_line_ids = sorted_repartition_lines(
                &record.recs("refund_repartition_line_ids").await?,
            )
            .await?;
            let invoice_value = super::rec_ids_value(&invoice_repartition_line_ids)?;
            let refund_value = super::rec_ids_value(&refund_repartition_line_ids)?;
            record.call("_check_repartition_lines", &[invoice_value.clone()], &Object::new()).await?;
            record.call("_check_repartition_lines", &[refund_value.clone()], &Object::new()).await?;

            if invoice_repartition_line_ids.len() != refund_repartition_line_ids.len() {
                return Err(OdooError::validation(
                    "Invoice and credit note distribution should have the same number of lines.",
                ));
            }

            if !has_tax_repartition(&invoice_repartition_line_ids).await?
                || !has_tax_repartition(&refund_repartition_line_ids).await?
            {
                return Err(OdooError::validation(
                    "Invoice and credit note repartition should have at least one tax repartition line.",
                ));
            }

            let invoice_lines = invoice_repartition_line_ids.iter().collect::<Vec<_>>();
            let refund_lines = refund_repartition_line_ids.iter().collect::<Vec<_>>();
            for (inv_rep_ln, ref_rep_ln) in invoice_lines.iter().zip(refund_lines.iter()) {
                if inv_rep_ln.get("repartition_type").await? != ref_rep_ln.get("repartition_type").await?
                    || !inv_rep_ln.get("factor_percent").await?.py_eq(&ref_rep_ln.get("factor_percent").await?)
                {
                    return Err(OdooError::validation(
                        "Invoice and credit note distribution should match (same percentages, in the same order).",
                    ));
                }
            }

            let tax_reps = invoice_repartition_line_ids
                .filtered(|tax_rep| {
                    Box::pin(async move { Ok(tax_rep.get("repartition_type").await? == v!("tax")) })
                })
                .await?;
            let positive = tax_reps
                .filtered(|tax_rep| {
                    Box::pin(async move { Ok(tax_rep.get("factor").await?.to_f64().unwrap_or(0.0) > 0.0) })
                })
                .await?;
            let total_pos_factor = sum_factors(&positive).await?;
            if odoo_tools::float_utils::float_compare(total_pos_factor, 1.0, Some(2), None)? != 0 {
                return Err(OdooError::validation(
                    "Invoice and credit note distribution should have a total factor (+) equals to 100.",
                ));
            }
            let negative = tax_reps
                .filtered(|tax_rep| {
                    Box::pin(async move { Ok(tax_rep.get("factor").await?.to_f64().unwrap_or(0.0) < 0.0) })
                })
                .await?;
            let total_neg_factor = sum_factors(&negative).await?;
            if total_neg_factor != 0.0
                && odoo_tools::float_utils::float_compare(total_neg_factor, -1.0, Some(2), None)? != 0
            {
                return Err(OdooError::validation(
                    "Invoice and credit note distribution should have a total factor (-) equals to 100.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

/// `lines.sorted(lambda l: (l.sequence, l.id))` (account_tax.py:538).
async fn sorted_repartition_lines(lines: &Records) -> OdooResult<Records> {
    lines
        .sorted_by(
            |line| async move {
                Ok(Value::Tuple(vec![line.get("sequence").await?, line.id()?.to_value()]))
            },
            false,
        )
        .await
}

/// `lines.filtered(lambda x: x.repartition_type == 'tax')` — non-empty?
async fn has_tax_repartition(lines: &Records) -> OdooResult<bool> {
    let tax_lines = lines
        .filtered(|line| {
            Box::pin(async move { Ok(line.get("repartition_type").await? == v!("tax")) })
        })
        .await?;
    Ok(!tax_lines.is_empty())
}

/// `sum(lines.mapped('factor'))`.
async fn sum_factors(lines: &Records) -> OdooResult<f64> {
    let mut total = 0.0;
    for line in lines.iter() {
        total += line.get("factor").await?.to_f64().unwrap_or(0.0);
    }
    Ok(total)
}

method! {
    /// `_check_children_scope()` — `@api.constrains('children_tax_ids',
    /// 'type_tax_use')` (account_tax.py:566).
    pub async fn _check_children_scope(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for tax in recs.iter() {
            let has_cycle = super::call_value(
                tax.call("_has_cycle", &[v!("children_tax_ids")], &Object::new()).await?,
            );
            if has_cycle.is_truthy() {
                let name = tax.get("name").await?.to_string();
                return Err(OdooError::validation(format!("Recursion found for tax “{name}”.")));
            }
            let type_tax_use = tax.get("type_tax_use").await?;
            let tax_scope = tax.get("tax_scope").await?;
            for child in tax.recs("children_tax_ids").await?.iter() {
                let child_type_tax_use = child.get("type_tax_use").await?;
                if child_type_tax_use != v!("none") && child_type_tax_use != type_tax_use {
                    return Err(OdooError::validation(
                        "The application scope of taxes in a group must be either the same as the group or left empty.",
                    ));
                }
                let child_tax_scope = child.get("tax_scope").await?;
                if !child_tax_scope.py_eq(&tax_scope) && !child_tax_scope.py_eq(&Value::Bool(false)) {
                    return Err(OdooError::validation(
                        "The application scope of taxes in a group must be either the same as the group or left empty.",
                    ));
                }
                if child.get("amount_type").await? == v!("group") {
                    return Err(OdooError::validation("Nested group of taxes are not allowed."));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_company_consistency()` — `@api.constrains('company_id')`
    /// (account_tax.py:583).
    pub async fn _check_company_consistency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if matches!(recs.env().context().get("from_account_tax_creation"), Some(Value::Bool(true))) {
            // we're creating a new tax, skip usage consistency check as there
            // could not be any usage prior to its creation.
            return Ok(Ret::None);
        }
        let groups = recs.grouped_field("company_id").await?;
        for (_key, (company_value, taxes)) in groups {
            let tax_ids = super::ids_value_list(&taxes);
            let move_line = recs.model("account.move.line");
            let domain = v!([
                "|",
                v!(["tax_line_id", "in", tax_ids.clone()]),
                v!(["tax_ids", "in", tax_ids]),
                "!",
                v!(["company_id", "child_of", company_value.clone()]),
            ]);
            if move_line.search_count(&domain, Some(1)).await? > 0 {
                return Err(OdooError::user(
                    "You can't change the company of your tax since there are some journal items linked to it.",
                ));
            }
        }
        Ok(Ret::None)
    }
}
