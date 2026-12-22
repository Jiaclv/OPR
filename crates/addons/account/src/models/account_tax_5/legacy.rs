//! The legacy `compute_all` API and the tax/company helpers of
//! `odoo/addons/account/models/account_tax.py` lines 4893-5063 (unit
//! account-mdl-account_tax_5): `flatten_taxes_hierarchy`, `get_tax_tags`,
//! `compute_all`, `_filter_taxes_by_company`, `_fix_tax_included_price`,
//! `_fix_tax_included_price_company`, `_get_description_plaintext` and the
//! `unlink_except_tax_used` delete guard.
//!
//! `compute_all` is the pre-`_prepare_base_line_for_taxes_computation`
//! public API: it builds a one-line base line through the unit
//! account-mdl-account_tax_3 helpers (dynamic calls — the recordsets travel
//! as ids, contract §14, and the mutator calls return the updated base line),
//! then converts the resulting tax details back to the historical dict shape.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_tools::mail::{html2plaintext, is_html_empty};

use super::{
    call_value, ids_of_value, ids_value, recs_of_value, record_id_value, req_object, updated_base_line,
};

// ---------------------------------------------------------------------------
// flatten_taxes_hierarchy / get_tax_tags (account_tax.py:4893-4900)
// ---------------------------------------------------------------------------

method! {
    /// `flatten_taxes_hierarchy(self)` (account_tax.py:4893): the taxes of
    /// `self` and their children, flattened and sorted.
    ///
    /// Python: `self._flatten_taxes_and_sort_them()[0]` — the defining method
    /// lives in unit account-mdl-account_tax_2 (dynamic call). Its port may
    /// return the taxes as a recordset, as ids, or as the
    /// `(sorted_taxes, group_per_tax)` tuple; all three shapes are accepted
    /// here, the group map is not carried through this wrapper (no caller of
    /// `flatten_taxes_hierarchy` uses it).
    pub async fn flatten_taxes_hierarchy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ret = recs.call("_flatten_taxes_and_sort_them", &[], &Object::new()).await?;
        let taxes = match ret {
            Ret::Records(taxes) => taxes,
            Ret::None => recs.model("account.tax").browse(()),
            Ret::Value(value) => {
                // the `(sorted_taxes, group_per_tax)` tuple travels as a
                // `Value::Tuple`; plain ids travel as an `Int` or an array
                let sorted_taxes = match value {
                    Value::Tuple(items) if items.len() == 2 => items[0].clone(),
                    value => value,
                };
                recs.model("account.tax").browse(ids_of_value(&sorted_taxes))
            }
        };
        Ok(Ret::Records(taxes))
    }
}

method! {
    /// `get_tax_tags(self, is_refund, repartition_type)` (account_tax.py:4896):
    /// the tax grids of the repartition lines of `self` for the given
    /// document side.
    pub async fn get_tax_tags(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let is_refund: bool = p.get("is_refund", false)?;
        let repartition_type: String = p.get("repartition_type", String::new())?;
        p.done()?;
        let document_type = if is_refund { "refund" } else { "invoice" };

        // self.repartition_line_ids.filtered(
        //     lambda x: x.repartition_type == repartition_type
        //               and x.document_type == document_type).mapped('tag_ids')
        let rep_lines = recs.recs("repartition_line_ids").await?;
        let repartition_type_value = Value::from(repartition_type.as_str());
        let document_type_value = Value::from(document_type);
        let filtered = rep_lines
            .filtered(|rep_line| {
                let repartition_type_value = repartition_type_value.clone();
                let document_type_value = document_type_value.clone();
                Box::pin(async move {
                    Ok(rep_line.get("repartition_type").await? == repartition_type_value
                        && rep_line.get("document_type").await? == document_type_value)
                })
            })
            .await?;
        let tags = filtered.mapped_recs("tag_ids").await?;
        Ok(Ret::Records(tags))
    }
}

// ---------------------------------------------------------------------------
// compute_all (account_tax.py:4902-5019)
// ---------------------------------------------------------------------------

method! {
    /// `compute_all(self, price_unit, currency=None, quantity=1.0,
    /// product=None, partner=None, is_refund=False, handle_price_include=True,
    /// include_caba_tags=False, rounding_method=None, document_tax_mode=None)`
    /// (account_tax.py:4902): compute all information required to apply taxes
    /// (in self + their children in case of a tax group). We consider the
    /// sequence of the parent for group of taxes.
    /// Eg. considering letters as taxes and alphabetic order as sequence:
    /// `[G, B([A, D, F]), E, C]` will be computed as `[A, D, F, C, E, G]`.
    ///
    /// :param price_unit: The unit price of the line to compute taxes on.
    /// :param currency: The optional currency in which the price_unit is expressed.
    /// :param quantity: The optional quantity of the product to compute taxes on.
    /// :param product: The optional product to compute taxes on.
    ///     Used to get the tags to apply on the lines.
    /// :param partner: The optional partner compute taxes on.
    ///     Used to retrieve the lang to build strings and for potential extensions.
    /// :param is_refund: The optional boolean indicating if this is a refund.
    /// :param handle_price_include: Used when we need to ignore all tax
    ///     included in price. If False, it means the amount passed to this
    ///     method will be considered as the base of all computations.
    /// :param include_caba_tags: The optional boolean indicating if CABA tags
    ///     need to be taken into account.
    /// :returns: A dict with the keys `total_excluded`, `total_included`,
    ///     `total_void`, `base_tags` and `taxes` (one dict per repartition
    ///     line of each tax of `self`).
    ///
    /// The recordset arguments travel as ids (contract §14); the base line
    /// built by unit account-mdl-account_tax_3 is a `Value` dict whose
    /// recordset entries carry ids too.
    pub async fn compute_all(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price_unit: Value = p.get("price_unit", Value::Bool(false))?;
        let currency: Value = p.opt("currency")?.unwrap_or(Value::Bool(false));
        let quantity: Value = p.get("quantity", Value::from(1.0))?;
        let product: Value = p.opt("product")?.unwrap_or(Value::Bool(false));
        let partner: Value = p.opt("partner")?.unwrap_or(Value::Bool(false));
        let is_refund: bool = p.get("is_refund", false)?;
        let handle_price_include: bool = p.get("handle_price_include", true)?;
        let include_caba_tags: bool = p.get("include_caba_tags", false)?;
        let rounding_method: Value = p.opt("rounding_method")?.unwrap_or(Value::Null);
        let document_tax_mode: Value = p.opt("document_tax_mode")?.unwrap_or(Value::Null);
        p.done()?;

        // if not self: company = self.env.company
        // else: company = self[0].company_id._accessible_branches()[:1] or self[0].company_id
        let company = if recs.is_empty() {
            recs.env().company().await?
        } else {
            let first_company = recs.at(0)?.recs("company_id").await?;
            let branches_value = call_value(first_company.call("_accessible_branches", &[], &Object::new()).await?);
            let branches = recs
                .model("res.company")
                .browse(ids_of_value(&branches_value))
                .slice(0, Some(1));
            if branches.is_empty() {
                first_company
            } else {
                branches
            }
        };
        let company_value = ids_value(&company);

        // currency = currency or company.currency_id
        let currency_value = if currency.is_truthy() {
            currency.clone()
        } else {
            company.get("currency_id").await?
        };
        let currency = recs_of_value(&currency_value, &recs.model("res.currency"));

        // special_mode
        let special_mode = if recs.env().context().contains_key("force_price_include") {
            let force = recs.env().context().get("force_price_include").cloned().unwrap_or(Value::Bool(false));
            if force.is_truthy() {
                Value::from("total_included")
            } else {
                Value::from("total_excluded")
            }
        } else if !handle_price_include {
            Value::from("total_excluded")
        } else {
            Value::Bool(false)
        };

        // base_line = self._prepare_base_line_for_taxes_computation(None, ...)
        let base_line = call_value(
            recs
                .call(
                    "_prepare_base_line_for_taxes_computation",
                    &[Value::Null],
                    &vals! {
                        "partner_id": partner.clone(),
                        "currency_id": currency_value.clone(),
                        "product_id": product.clone(),
                        "tax_ids": ids_value(recs),
                        "price_unit": price_unit.clone(),
                        "quantity": quantity.clone(),
                        "is_refund": is_refund,
                        "special_mode": special_mode,
                        "document_tax_mode": document_tax_mode.clone(),
                    },
                )
                .await?,
        );

        // self._add_tax_details_in_base_line(base_line, company, rounding_method=rounding_method)
        let ret = recs
            .call(
                "_add_tax_details_in_base_line",
                &[base_line.clone(), company_value.clone()],
                &vals! {"rounding_method": rounding_method},
            )
            .await?;
        let base_line = updated_base_line(ret, base_line);

        // self.with_context(compute_all_use_raw_base_lines=True)
        //     ._add_accounting_data_to_base_line_tax_details(base_line, company,
        //                                                    include_caba_tags=include_caba_tags)
        let with_raw_base_lines = recs.with_context(vals! {"compute_all_use_raw_base_lines": v!(true)});
        let ret = with_raw_base_lines
            .call(
                "_add_accounting_data_to_base_line_tax_details",
                &[base_line.clone(), company_value.clone()],
                &vals! {"include_caba_tags": include_caba_tags},
            )
            .await?;
        let base_line = updated_base_line(ret, base_line);

        let base_line = req_object(&base_line, "base_line")?;
        let tax_details = base_line
            .get("tax_details")
            .and_then(|value| value.as_object().cloned())
            .ok_or_else(|| OdooError::internal("KeyError: base_line['tax_details']"))?;
        let raw_total_excluded_currency = tax_details
            .get("raw_total_excluded_currency")
            .and_then(Value::to_f64)
            .ok_or_else(|| OdooError::internal("KeyError: tax_details['raw_total_excluded_currency']"))?;
        let mut total_void = raw_total_excluded_currency;
        let mut total_excluded = raw_total_excluded_currency;
        let mut total_included = tax_details
            .get("raw_total_included_currency")
            .and_then(Value::to_f64)
            .ok_or_else(|| OdooError::internal("KeyError: tax_details['raw_total_included_currency']"))?;

        // Convert to the 'old' compute_all api (account_tax.py:4983-5007).
        let mut taxes: Vec<Value> = Vec::new();
        for tax_data in tax_details.get("taxes_data").and_then(Value::as_slice).unwrap_or(&[]) {
            let tax_data = req_object(tax_data, "tax_details['taxes_data'] entry")?;
            let tax_value = tax_data.get("tax").cloned().ok_or_else(|| OdooError::internal("KeyError: tax_data['tax']"))?;
            let tax = recs_of_value(&tax_value, &recs.model("account.tax"));
            let raw_base_amount_currency = tax_data
                .get("raw_base_amount_currency")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: tax_data['raw_base_amount_currency']"))?;
            let is_reverse_charge = tax_data
                .get("is_reverse_charge")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: tax_data['is_reverse_charge']"))?;
            let group = tax_data.get("group").cloned().ok_or_else(|| OdooError::internal("KeyError: tax_data['group']"))?;

            // 'name': partner and tax.with_context(lang=partner.lang).name or tax.name
            let tax_name = tax.get("name").await?;
            let name = if partner.is_truthy() {
                let partner_recs = recs_of_value(&partner, &recs.model("res.partner"));
                let lang = partner_recs.get("lang").await?;
                let tax_in_lang = tax.with_context(vals! {"lang": lang});
                let name_in_lang = tax_in_lang.get("name").await?;
                if name_in_lang.is_truthy() {
                    name_in_lang
                } else {
                    tax_name
                }
            } else {
                tax_name
            };

            for tax_rep_data in tax_data.get("tax_reps_data").and_then(Value::as_slice).unwrap_or(&[]) {
                let tax_rep_data = req_object(tax_rep_data, "tax_data['tax_reps_data'] entry")?;
                let rep_line_value = tax_rep_data
                    .get("tax_rep")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: tax_rep_data['tax_rep']"))?;
                let rep_line = recs_of_value(&rep_line_value, &recs.model("account.tax.repartition.line"));
                let tax_amount_currency = tax_rep_data
                    .get("tax_amount_currency")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: tax_rep_data['tax_amount_currency']"))?;
                let account_value = tax_rep_data
                    .get("account")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: tax_rep_data['account']"))?;
                let tax_tags = tax_rep_data
                    .get("tax_tags")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: tax_rep_data['tax_tags']"))?;
                let rep_taxes = tax_rep_data
                    .get("taxes")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: tax_rep_data['taxes']"))?;

                // 'price_include': tax._is_price_included(base_line['document_tax_mode'])
                let price_include = call_value(
                    tax.call("_is_price_included", &[document_tax_mode.clone()], &Object::new()).await?,
                );

                taxes.push(vals! {
                    "id": record_id_value(&tax_value, "tax")?,
                    "name": name.clone(),
                    "amount": tax_amount_currency.clone(),
                    "base": raw_base_amount_currency.clone(),
                    "sequence": tax.get("sequence").await?,
                    "account_id": record_id_value(&account_value, "tax_rep_data['account']")?,
                    "analytic": tax.get("analytic").await?,
                    "use_in_tax_closing": rep_line.get("use_in_tax_closing").await?,
                    "is_reverse_charge": is_reverse_charge.clone(),
                    "price_include": price_include,
                    "tax_exigibility": tax.get("tax_exigibility").await?,
                    "tax_repartition_line_id": record_id_value(&rep_line_value, "rep_line")?,
                    "group": group.clone(),
                    "tag_ids": ids_list_of(&tax_tags),
                    "tax_ids": ids_list_of(&rep_taxes),
                }.into());
                // if not rep_line.account_id: total_void += tax_rep_data['tax_amount_currency']
                let rep_account = rep_line.get("account_id").await?;
                if !rep_account.is_truthy() {
                    total_void += tax_amount_currency
                        .to_f64()
                        .ok_or_else(|| OdooError::internal("tax_amount_currency is not a float"))?;
                }
            }
        }

        // if self.env.context.get('round_base', True): round the totals
        let round_base = recs
            .env()
            .context()
            .get("round_base")
            .map(|value| value.is_truthy())
            .unwrap_or(true);
        if round_base {
            total_excluded = super::currency_round(&currency, total_excluded).await?;
            total_included = super::currency_round(&currency, total_included).await?;
        }

        Ok(Ret::Value(vals! {
            "base_tags": ids_list_of(&base_line.get("tax_tag_ids").cloned().unwrap_or(Value::Bool(false))),
            "taxes": Value::from_vec(taxes),
            "total_excluded": total_excluded,
            "total_included": total_included,
            "total_void": total_void,
        }.into()))
    }
}

/// `recordset.ids` of the recordset a value stands for: the stored ids as a
/// list of int values (`[]` for an empty recordset; Python skips the new ids).
fn ids_list_of(value: &Value) -> Value {
    Value::from_vec(
        ids_of_value(value)
            .iter()
            .filter_map(|id| id.as_i64().map(Value::Int))
            .collect::<Vec<_>>(),
    )
}

// ---------------------------------------------------------------------------
// _filter_taxes_by_company (account_tax.py:5021-5033)
// ---------------------------------------------------------------------------

method! {
    /// `_filter_taxes_by_company(self, company=None)` (account_tax.py:5021):
    /// filter taxes by the given company. It goes through the company
    /// hierarchy until a tax is found.
    ///
    /// The `company` argument travels as ids (contract §14).
    pub async fn _filter_taxes_by_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.opt("company")?.unwrap_or(Value::Bool(false));
        p.done()?;

        if recs.is_empty() {
            // `if not self: return self`
            return Ok(Ret::Records(recs.clone()));
        }

        let mut company = if company_value.is_truthy() {
            recs_of_value(&company_value, &recs.model("res.company"))
        } else {
            recs.env().company().await?
        };
        let mut taxes = recs.model("account.tax");
        while taxes.is_empty() && !company.is_empty() {
            let company_filter = company.clone();
            taxes = recs
                .filtered(|tax| {
                    let company_filter = company_filter.clone();
                    Box::pin(async move { Ok(tax.recs("company_id").await? == company_filter) })
                })
                .await?;
            // company = company.sudo().parent_id
            company = company.sudo(true).recs("parent_id").await?;
        }
        Ok(Ret::Records(taxes))
    }
}

// ---------------------------------------------------------------------------
// _fix_tax_included_price / _fix_tax_included_price_company
// (account_tax.py:5036-5052)
// ---------------------------------------------------------------------------

method! {
    /// `_fix_tax_included_price(self, price, prod_taxes, line_taxes,
    /// document_tax_mode=None)` (account_tax.py:5036), `@api.model`:
    /// subtract tax amount from price when corresponding "price included"
    /// taxes do not apply. FIXME get currency in param?
    ///
    /// The recordset arguments travel as ids (contract §14).
    pub async fn _fix_tax_included_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price: Value = p.get("price", Value::Bool(false))?;
        let prod_taxes_value: Value = p.get("prod_taxes", Value::Bool(false))?;
        let line_taxes_value: Value = p.get("line_taxes", Value::Bool(false))?;
        let document_tax_mode: Value = p.opt("document_tax_mode")?.unwrap_or(Value::Null);
        p.done()?;

        // prod_taxes = prod_taxes._origin; line_taxes = line_taxes._origin
        let prod_taxes = recs_of_value(&prod_taxes_value, &recs.model("account.tax")).origin();
        let line_taxes = recs_of_value(&line_taxes_value, &recs.model("account.tax")).origin();
        // incl_tax = prod_taxes.filtered(
        //     lambda tax: tax not in line_taxes
        //                 and tax._is_price_included(document_tax_mode))
        let incl_tax = prod_taxes
            .filtered(|tax| {
                let line_taxes = line_taxes.clone();
                let document_tax_mode = document_tax_mode.clone();
                Box::pin(async move {
                    if line_taxes.contains(tax)? {
                        return Ok(false);
                    }
                    let price_include =
                        call_value(tax.call("_is_price_included", &[document_tax_mode], &Object::new()).await?);
                    Ok(price_include.is_truthy())
                })
            })
            .await?;
        // if incl_tax: return incl_tax.compute_all(price)['total_excluded']
        if !incl_tax.is_empty() {
            let result = call_value(incl_tax.call("compute_all", &[price.clone()], &Object::new()).await?);
            let result = req_object(&result, "compute_all() result")?;
            let total_excluded = result
                .get("total_excluded")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: compute_all() result['total_excluded']"))?;
            return Ok(Ret::Value(total_excluded));
        }
        Ok(Ret::Value(price))
    }
}

method! {
    /// `_fix_tax_included_price_company(self, price, prod_taxes, line_taxes,
    /// company_id, document_tax_mode=None)` (account_tax.py:5047),
    /// `@api.model`.
    pub async fn _fix_tax_included_price_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price: Value = p.get("price", Value::Bool(false))?;
        let mut prod_taxes: Value = p.get("prod_taxes", Value::Bool(false))?;
        let mut line_taxes: Value = p.get("line_taxes", Value::Bool(false))?;
        let company_id: Value = p.get("company_id", Value::Bool(false))?;
        let document_tax_mode: Value = p.opt("document_tax_mode")?.unwrap_or(Value::Null);
        p.done()?;

        if company_id.is_truthy() {
            // To keep the same behavior as in _compute_tax_id
            let model = recs.model("account.tax");
            prod_taxes = call_value(
                recs_of_value(&prod_taxes, &model)
                    .call("_filter_taxes_by_company", &[company_id.clone()], &Object::new())
                    .await?,
            );
            line_taxes = call_value(
                recs_of_value(&line_taxes, &model)
                    .call("_filter_taxes_by_company", &[company_id], &Object::new())
                    .await?,
            );
        }
        recs
            .call("_fix_tax_included_price", &[price, prod_taxes, line_taxes, document_tax_mode], &Object::new())
            .await
    }
}

// ---------------------------------------------------------------------------
// _get_description_plaintext (account_tax.py:5054-5058)
// ---------------------------------------------------------------------------

method! {
    /// `_get_description_plaintext(self)` (account_tax.py:5054): the tax
    /// description as plain text (`''` for an empty description).
    pub async fn _get_description_plaintext(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let description = recs.get("description").await?;
        // Python passes the field value, `False` when unset
        let description = match &description {
            Value::Str(text) => Some(text.as_str()),
            _ => None,
        };
        // if is_html_empty(self.description): return ''
        if is_html_empty(description) {
            return Ok(Ret::Value(Value::from("")));
        }
        // return html2plaintext(self.description)
        Ok(Ret::Value(Value::from(html2plaintext(description, None, false))))
    }
}

// ---------------------------------------------------------------------------
// unlink_except_tax_used (account_tax.py:5060-5063)
// ---------------------------------------------------------------------------

method! {
    /// `unlink_except_tax_used(self)` (account_tax.py:5061),
    /// `@api.ondelete(at_uninstall=False)`: taxes currently in use cannot be
    /// deleted, consider archiving them instead.
    pub async fn unlink_except_tax_used(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // if any(self.mapped('is_used')):
        let is_used = recs.mapped("is_used").await?;
        if is_used.iter().any(Value::is_truthy) {
            // raise ValidationError(self.env._("You cannot delete taxes that
            //     are currently in use. Consider archiving them instead."))
            return Err(OdooError::validation(
                "You cannot delete taxes that are currently in use. Consider archiving them instead.",
            ));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests (null-cursor fixtures; see the entry file)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;
    use std::sync::Arc;

    use odoo::sql_db::Cursor;
    use odoo_orm::addon::ModelDef as _;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::Method;
    use odoo_orm::method::MethodCtx;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    // the extension of the parent module (this submodule is a child of it)
    use super::super::AccountTaxPart5;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the given overrides over the base method chains, most-derived
    /// first, like the registry composition does.
    fn install(mut class: ModelClass, overrides: Vec<Method>) -> ModelClass {
        let mut names: Vec<String> = Vec::new();
        let mut grouped: HashMap<String, Vec<Method>> = HashMap::new();
        for method in overrides {
            let name = method.name.to_string();
            if !grouped.contains_key(&name) {
                names.push(name.clone());
            }
            grouped.entry(name).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            let name = method.name.to_string();
            if !grouped.contains_key(&name) {
                names.push(name.clone());
            }
            grouped.entry(name).or_default().push(method);
        }
        for name in names {
            let list = grouped.remove(&name).unwrap_or_default();
            class.methods.insert(name, Arc::new(MethodChain::from_methods(list)));
        }
        class
    }

    /// A minimal class with the given fields (set up), for the comodels the
    /// methods touch.
    fn stub_class(name: &str, fields: Vec<FieldDef>) -> ModelClass {
        let mut class = ModelClass::new(name, ModelMeta::new(name));
        for field in fields {
            class.fields.insert(field.name.clone(), defined(name, field));
        }
        class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
        install(class, Vec::new())
    }

    /// The unit's `account.tax` class, with the fields the tested methods
    /// read, its methods installed over the base ones, and optional extra
    /// overrides (test fakes of the sibling units' methods).
    fn tax_class(extra: Vec<Method>) -> ModelClass {
        let mut class = ModelClass::new("account.tax", ModelMeta::extending(&["account.tax"]));
        for field in [
            FieldDef::char("name"),
            FieldDef::html("description"),
            FieldDef::boolean("is_used"),
            FieldDef::many2one("company_id", "res.company"),
            FieldDef::integer("sequence"),
            FieldDef::many2many("tax_tag_ids", "account.account.tag", "", "", ""),
            FieldDef::one2many("repartition_line_ids", "account.tax.repartition.line", "tax_id"),
        ] {
            class.fields.insert(field.name.clone(), defined("account.tax", field));
        }
        class.fields.insert("id".to_string(), defined("account.tax", FieldDef::id()));
        let mut methods = AccountTaxPart5.methods();
        methods.extend(extra);
        install(class, methods)
    }

    /// A registry with `account.tax`, `account.tax.repartition.line`,
    /// `res.company` and `account.account.tag` stubs, on a null-cursor
    /// superuser environment.
    fn test_env(extra_tax_methods: Vec<Method>) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.tax", Arc::new(tax_class(extra_tax_methods)));
        registry.set_model(
            "account.tax.repartition.line",
            Arc::new(stub_class(
                "account.tax.repartition.line",
                vec![
                    FieldDef::selection(
                        "repartition_type",
                        odoo_orm::fields::SelectionSpec::Static(vec![
                            ("base".into(), "Base".into()),
                            ("tax".into(), "of tax".into()),
                        ]),
                    ),
                    FieldDef::selection(
                        "document_type",
                        odoo_orm::fields::SelectionSpec::Static(vec![
                            ("invoice".into(), "Invoice".into()),
                            ("refund".into(), "Refund".into()),
                        ]),
                    ),
                    FieldDef::many2many("tag_ids", "account.account.tag", "", "", ""),
                ],
            )),
        );
        registry.set_model(
            "res.company",
            Arc::new(stub_class(
                "res.company",
                vec![FieldDef::many2one("parent_id", "res.company"), FieldDef::char("parent_path")],
            )),
        );
        registry.set_model(
            "account.account.tag",
            Arc::new(stub_class("account.account.tag", vec![FieldDef::char("name")])),
        );
        Environment::new(
            Cursor::null("test_db"),
            odoo::init::SUPERUSER_ID,
            Object::new(),
            true,
            Arc::new(registry),
        )
        .expect("environment")
    }

    /// A seeded `account.tax` record.
    async fn tax_of(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("account.tax").browse(vec![Id::Db(id)]);
        recs.update_cache(values, false).await.expect("seed the tax");
        recs
    }

    /// A seeded `account.tax.repartition.line` record.
    async fn rep_line_of(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("account.tax.repartition.line").browse(vec![Id::Db(id)]);
        recs.update_cache(values, false).await.expect("seed the repartition line");
        recs
    }

    /// `get_tax_tags(is_refund, repartition_type)` keeps only the
    /// repartition lines of the given side and unions their tags
    /// (account_tax.py:4896).
    #[tokio::test]
    async fn test_get_tax_tags_filters_by_document_and_repartition_type() {
        let env = test_env(Vec::new());
        // line 1: invoice / tax with tags 10, 11 — line 2: refund / tax with
        // tag 12 — line 3: invoice / base with tag 13
        rep_line_of(&env, 1, vals! {"repartition_type": "tax", "document_type": "invoice", "tag_ids": v!([10, 11])}).await;
        rep_line_of(&env, 2, vals! {"repartition_type": "tax", "document_type": "refund", "tag_ids": v!([12])}).await;
        rep_line_of(&env, 3, vals! {"repartition_type": "base", "document_type": "invoice", "tag_ids": v!([13])}).await;
        let tax = tax_of(&env, 7, vals! {"repartition_line_ids": v!([1, 2, 3])}).await;

        let ret = tax.call("get_tax_tags", &[v!(false), v!("tax")], &Object::new()).await.expect("get_tax_tags");
        let tags = match ret {
            Ret::Records(tags) => tags,
            other => panic!("get_tax_tags must return a recordset, got {other:?}"),
        };
        assert_eq!(tags.model_name(), "account.account.tag");
        assert_eq!(
            tags.ids().iter().map(|id| id.as_i64()).collect::<Vec<_>>(),
            vec![Some(10), Some(11)],
        );

        // the refund side
        let ret = tax.call("get_tax_tags", &[v!(true), v!("tax")], &Object::new()).await.expect("get_tax_tags");
        let Ret::Records(tags) = ret else {
            panic!("get_tax_tags must return a recordset");
        };
        assert_eq!(tags.ids().iter().map(|id| id.as_i64()).collect::<Vec<_>>(), vec![Some(12)]);
    }

    /// `_filter_taxes_by_company` walks up the company hierarchy until a tax
    /// is found (account_tax.py:5021).
    #[tokio::test]
    async fn test_filter_taxes_by_company_walks_up_the_hierarchy() {
        let env = test_env(Vec::new());
        // company 2 is the parent of company 1; the tax belongs to company 2
        env.model("res.company").browse(vec![Id::Db(1)]).update_cache(vals! {"parent_id": v!(2)}, false).await.expect("seed");
        env.model("res.company").browse(vec![Id::Db(2)]).update_cache(vals! {"parent_id": v!(false)}, false).await.expect("seed");
        let tax = tax_of(&env, 7, vals! {"company_id": v!(2)}).await;

        let ret = tax
            .call("_filter_taxes_by_company", &[v!(1)], &Object::new())
            .await
            .expect("_filter_taxes_by_company");
        let Ret::Records(filtered) = ret else {
            panic!("_filter_taxes_by_company must return a recordset");
        };
        assert_eq!(filtered.ids().iter().map(|id| id.as_i64()).collect::<Vec<_>>(), vec![Some(7)]);

        // without a match anywhere in the chain: an empty recordset
        let other = tax_of(&env, 8, vals! {"company_id": v!(3)}).await;
        let ret = other
            .call("_filter_taxes_by_company", &[v!(1)], &Object::new())
            .await
            .expect("_filter_taxes_by_company");
        let Ret::Records(filtered) = ret else {
            panic!("_filter_taxes_by_company must return a recordset");
        };
        assert!(filtered.is_empty());
    }

    /// `_filter_taxes_by_company` on an empty recordset returns it
    /// (account_tax.py:5025).
    #[tokio::test]
    async fn test_filter_taxes_by_company_of_an_empty_recordset() {
        let env = test_env(Vec::new());
        let empty = env.model("account.tax");
        let ret = empty
            .call("_filter_taxes_by_company", &[], &Object::new())
            .await
            .expect("_filter_taxes_by_company");
        let Ret::Records(filtered) = ret else {
            panic!("_filter_taxes_by_company must return a recordset");
        };
        assert!(filtered.is_empty());
    }

    /// `_get_description_plaintext` (account_tax.py:5054): `''` for an empty
    /// description, the plain text of the html otherwise.
    #[tokio::test]
    async fn test_get_description_plaintext() {
        let env = test_env(Vec::new());
        let tax = tax_of(&env, 7, vals! {"description": Value::Bool(false)}).await;
        let ret = tax.call("_get_description_plaintext", &[], &Object::new()).await.expect("plaintext");
        assert_eq!(call_value(ret), v!(""));

        let tax = tax_of(&env, 8, vals! {"description": v!("<p>Hello</p>")}).await;
        let ret = tax.call("_get_description_plaintext", &[], &Object::new()).await.expect("plaintext");
        assert_eq!(call_value(ret), v!("Hello"));

        // an empty html body is empty too
        let tax = tax_of(&env, 9, vals! {"description": v!("<p></p>")}).await;
        let ret = tax.call("_get_description_plaintext", &[], &Object::new()).await.expect("plaintext");
        assert_eq!(call_value(ret), v!(""));
    }

    /// `unlink_except_tax_used` (account_tax.py:5061): a `ValidationError`
    /// when any tax of `self` is in use.
    #[tokio::test]
    async fn test_unlink_except_tax_used() {
        let env = test_env(Vec::new());
        let tax = tax_of(&env, 7, vals! {"is_used": v!(false)}).await;
        assert!(tax.call("unlink_except_tax_used", &[], &Object::new()).await.is_ok());

        let tax = tax_of(&env, 8, vals! {"is_used": v!(true)}).await;
        let error = tax.call("unlink_except_tax_used", &[], &Object::new()).await.expect_err("must refuse");
        assert!(error.is_user_error());
        assert!(error.to_string().contains("currently in use"));
    }

    /// `flatten_taxes_hierarchy` (account_tax.py:4893) reads the first
    /// element of `_flatten_taxes_and_sort_them`, whichever shape the
    /// defining unit's port returns it in.
    #[tokio::test]
    async fn test_flatten_taxes_hierarchy_shapes() {
        // a recordset result
        let fake_records = Method::new("_flatten_taxes_and_sort_them", fake_flatten_records);
        let env = test_env(vec![fake_records]);
        let tax = env.model("account.tax").browse(vec![Id::Db(1)]);
        let ret = tax.call("flatten_taxes_hierarchy", &[], &Object::new()).await.expect("flatten");
        let Ret::Records(flattened) = ret else {
            panic!("flatten_taxes_hierarchy must return a recordset");
        };
        assert_eq!(
            flattened.ids().iter().map(|id| id.as_i64()).collect::<Vec<_>>(),
            vec![Some(3), Some(5)],
        );

        // a `(sorted_taxes, group_per_tax)` tuple result
        let fake_tuple = Method::new("_flatten_taxes_and_sort_them", fake_flatten_tuple);
        let env = test_env(vec![fake_tuple]);
        let tax = env.model("account.tax").browse(vec![Id::Db(1)]);
        let ret = tax.call("flatten_taxes_hierarchy", &[], &Object::new()).await.expect("flatten");
        let Ret::Records(flattened) = ret else {
            panic!("flatten_taxes_hierarchy must return a recordset");
        };
        assert_eq!(
            flattened.ids().iter().map(|id| id.as_i64()).collect::<Vec<_>>(),
            vec![Some(3), Some(5)],
        );
    }

    /// A test fake of `account.tax._flatten_taxes_and_sort_them` (unit
    /// account-mdl-account_tax_2) returning the taxes recordset.
    fn fake_flatten_records<'a>(
        recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        let recs = recs.clone();
        Box::pin(async move {
            Ok(Ret::Records(recs.model("account.tax").browse(vec![Id::Db(3), Id::Db(5)])))
        })
    }

    /// A test fake of `account.tax._flatten_taxes_and_sort_them` returning
    /// the Python `(sorted_taxes, group_per_tax)` tuple.
    fn fake_flatten_tuple<'a>(
        _recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        Box::pin(async move {
            Ok(Ret::Value(Value::Tuple(vec![
                Value::from_vec(vec![Value::Int(3), Value::Int(5)]),
                Value::Object(vals! {}),
            ])))
        })
    }

    /// `_fix_tax_included_price` (account_tax.py:5036): when no production
    /// tax is price-included outside the line taxes, the price is unchanged.
    #[tokio::test]
    async fn test_fix_tax_included_price_without_included_taxes() {
        let env = test_env(Vec::new());
        let recs = env.model("account.tax");
        // prod_taxes == line_taxes: nothing to subtract
        let ret = recs
            .call(
                "_fix_tax_included_price",
                &[v!(110.0), v!([1, 2]), v!([1, 2]), Value::Null],
                &Object::new(),
            )
            .await
            .expect("_fix_tax_included_price");
        assert_eq!(call_value(ret), v!(110.0));
    }

    /// `_fix_tax_included_price_company` (account_tax.py:5047) without a
    /// company passes straight through to `_fix_tax_included_price`.
    #[tokio::test]
    async fn test_fix_tax_included_price_company_without_company() {
        let env = test_env(Vec::new());
        let recs = env.model("account.tax");
        let ret = recs
            .call(
                "_fix_tax_included_price_company",
                &[v!(90.0), v!([1]), v!([1]), Value::Bool(false), Value::Null],
                &Object::new(),
            )
            .await
            .expect("_fix_tax_included_price_company");
        assert_eq!(call_value(ret), v!(90.0));
    }

    /// `_filter_taxes_by_company` needs `company_id` on `account.tax` and
    /// `parent_id` on `res.company` — both registered by this fixture.
    #[test]
    fn test_fixture_fields_are_registered() {
        let env = test_env(Vec::new());
        let tax = env.registry().get_model("account.tax").expect("tax class");
        assert!(tax.fields.contains_key("company_id"));
        assert!(tax.fields.contains_key("is_used"));
        assert!(tax.fields.contains_key("repartition_line_ids"));
        let company = env.registry().get_model("res.company").expect("company class");
        assert!(company.fields.contains_key("parent_id"));
    }

    /// The base method chains are installed, so the dynamic `search` /
    /// `filtered` calls of the methods reach the ORM.
    #[tokio::test]
    async fn test_tax_class_dispatches_to_the_base_methods() {
        let env = test_env(Vec::new());
        let recs = env.model("account.tax");
        // search on the null cursor returns no row
        let found = recs.search(&v!([v!(["id", "=", 1])]), 0, None, None).await.expect("search");
        assert!(found.is_empty());
    }
}
