//! Port of `odoo/addons/account/models/company.py`: the compute and inverse
//! methods of `ResCompany` (lines 433-607 and 1282-1290) and the
//! `company_default_for` hook bodies of `base/models/res_company.py` this
//! class wires into its company-dependent fields (unit account-mdl-company_2).

use odoo::prelude::*;

use odoo_orm::domains::Domain;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;
use odoo_tools::mail::is_html_empty;

use super::util::{id_or_false, ids_value_list, rec_ids_value, ref_vat, ret_records, ret_value};
use super::{STORNO_MANDATORY_COUNTRIES, STORNO_OPTIONAL_COUNTRIES};

// ---------------------------------------------------------------------------
// Computes (company.py:433-607).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_force_restrictive_audit_trail(self)` (company.py:433).
    pub async fn _compute_force_restrictive_audit_trail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            company.set("force_restrictive_audit_trail", false).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_domestic_fiscal_position_id(self)` (company.py:438): the
    /// domestic fiscal position — the position of the fiscal country (or of a
    /// country group the country belongs to), lowest sequence first.
    pub async fn _compute_domestic_fiscal_position_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let fiscal_country = company.recs("account_fiscal_country_id").await?;
            let country_group_ids = fiscal_country.recs("country_group_ids").await?;
            // Domain('country_id', '=', company.account_fiscal_country_id.id)
            let country_condition = Domain::condition("country_id", "=", id_or_false(&fiscal_country)?);
            // | Domain([('country_id', '=', False),
            //          ('country_group_id', 'in', ...country_group_ids.ids)])
            let group_condition = Domain::condition("country_id", "=", Value::Bool(false))
                | Domain::condition("country_group_id", "in", Value::from_vec(ids_value_list(&country_group_ids)?));
            let potential_domestic_fps = company
                .recs("fiscal_position_ids")
                .await?
                .filtered_domain(&(country_condition | group_condition))
                .await?
                // .sorted(lambda x: x.country_id.id or float('inf'))
                .sorted_by(
                    |x| {
                        Box::pin(async move {
                            let country = x.mapped_recs("country_id").await?;
                            Ok(match country.ids().first().and_then(|id| id.as_i64()) {
                                Some(id) => Value::Int(id),
                                None => Value::Float(f64::INFINITY),
                            })
                        }) as odoo_orm::fields::BoxedFieldFuture<'_, Value>
                    },
                    false,
                )
                .await?
                .sorted(Some("sequence"), false)
                .await?;
            let first = if potential_domestic_fps.is_empty() {
                Value::Bool(false)
            } else {
                id_or_false(&potential_domestic_fps.at(0)?)?
            };
            company.set("domestic_fiscal_position_id", first).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_account_fiscal_country_group_codes(self)` (company.py:450).
    pub async fn _compute_account_fiscal_country_group_codes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let fiscal_country = company.recs("account_fiscal_country_id").await?;
            let codes = if fiscal_country.is_empty() {
                v!([""])
            } else {
                fiscal_country.get("country_group_codes").await?
            };
            company.set("account_fiscal_country_group_codes", codes).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_multi_vat_foreign_country(self)` (company.py:465): the
    /// countries having a foreign VAT on a fiscal position of the company.
    pub async fn _compute_multi_vat_foreign_country(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let fiscal_position = recs.model("account.fiscal.position");
        // Python: *self.env['account.fiscal.position']._check_company_domain(self)
        let check_domain = ret_value(
            fiscal_position
                .call("_check_company_domain", &[rec_ids_value(recs)?], &Object::new())
                .await?,
            "_check_company_domain",
        )?;
        let mut domain: Vec<Value> = check_domain.as_slice().unwrap_or(&[]).to_vec();
        domain.push(v!(["foreign_vat", "!=", false]));
        let rows = fiscal_position
            ._read_group(
                &Value::from_vec(domain),
                &["company_id".to_string()],
                &["country_id:array_agg".to_string()],
                &[],
                0,
                None,
                None,
            )
            .await?;
        let mut company_to_foreign_vat_country: std::collections::HashMap<i64, Vec<Value>> = std::collections::HashMap::new();
        for row in rows {
            if let Some(items) = row.as_slice() {
                if let Some(company_id) = items.first().and_then(Value::as_i64) {
                    let country_ids = items.get(1).and_then(Value::as_slice).map(<[Value]>::to_vec).unwrap_or_default();
                    company_to_foreign_vat_country.insert(company_id, country_ids);
                }
            }
        }
        for company in recs.iter() {
            let country_ids = company
                .id()?
                .as_i64()
                .and_then(|id| company_to_foreign_vat_country.get(&id))
                .cloned()
                .unwrap_or_default();
            company.set("multi_vat_foreign_country_ids", Value::from_vec(country_ids)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_account_tax_fiscal_country(self)` (company.py:481): the
    /// fiscal country of the parent company, or the company's own country.
    pub async fn _compute_account_tax_fiscal_country(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let parent = record.recs("parent_id").await?;
            if !parent.is_empty() {
                let parent_country = parent.get("account_fiscal_country_id").await?;
                record.set("account_fiscal_country_id", parent_country).await?;
            } else {
                let current = record.get("account_fiscal_country_id").await?;
                if !current.is_truthy() {
                    let country = record.get("country_id").await?;
                    record.set("account_fiscal_country_id", country).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_account_enabled_tax_country_ids(self)` (company.py:489): the
    /// countries for which the company uses tax-related features.
    pub async fn _compute_account_enabled_tax_country_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let user_companies = recs.env().user().recs("company_ids").await?;
            if !user_companies.ids().contains(&record.id()?) {
                // can have access to the company form without having access to its content (see base.res_company_rule_erp_manager)
                record.set("account_enabled_tax_country_ids", Value::Bool(false)).await?;
                continue;
            }
            let fiscal_position = recs.model("account.fiscal.position");
            let check_domain = ret_value(
                fiscal_position
                    .call("_check_company_domain", &[rec_ids_value(&record.clone())?], &Object::new())
                    .await?,
                "_check_company_domain",
            )?;
            let mut domain: Vec<Value> = check_domain.as_slice().unwrap_or(&[]).to_vec();
            domain.push(v!(["foreign_vat", "!=", false]));
            let foreign_vat_fpos = fiscal_position.search(&Value::from_vec(domain), 0, None, None).await?;
            let foreign_countries = foreign_vat_fpos.mapped_recs("country_id").await?;
            let fiscal_country = record.recs("account_fiscal_country_id").await?;
            let combined = foreign_countries.concat_one(&fiscal_country)?;
            record.set("account_enabled_tax_country_ids", rec_ids_value(&combined)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_vat_disabled_available(self)` (company.py:502).
    pub async fn _compute_vat_disabled_available(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let codes = company.get("account_fiscal_country_group_codes").await?;
            let in_eu = codes
                .as_slice()
                .map(|items| items.iter().any(|code| code.as_str() == Some("EU")))
                .unwrap_or(false);
            let country_code = company.get("country_code").await?;
            let available = in_eu || country_code.as_str() == Some("CH");
            company.set("vat_disabled_available", Value::Bool(available)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_vat_disabled(self)` (company.py:507).
    pub async fn _compute_vat_disabled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let parent = company.recs("parent_id").await?;
            if !parent.is_empty() {
                let parent_vat_disabled = parent.get("vat_disabled").await?;
                company.set("vat_disabled", parent_vat_disabled).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_inverse_vat_disabled(self)` (company.py:512): enables or disables the
    /// sales taxes when the VAT applicability changes, and switches the
    /// default sale tax of the company.
    pub async fn _inverse_vat_disabled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let parent = company.recs("parent_id").await?;
            let vat_disabled_available = company.get("vat_disabled_available").await?;
            let chart_template = company.get("chart_template").await?;
            if !parent.is_empty() || !vat_disabled_available.is_truthy() || !chart_template.is_truthy() {
                continue;
            }
            let chart_template_model = recs.model("account.chart.template").with_company(&company).await?;
            let chart_template_data =
                super::util::call_object(&chart_template_model, "_get_chart_template_data", &[chart_template.clone()], &Object::new())
                    .await?;

            let tax_data = chart_template_data
                .get("account.tax")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut default_inactive_tax_ids: Vec<Value> = Vec::new();
            for (key, values) in &tax_data {
                let tax = ret_value(
                    chart_template_model
                        .call("ref", &[Value::from(key.as_str()), Value::Bool(false)], &vals! {"raise_if_not_found": false})
                        .await?,
                    "ref",
                )?;
                // `(tax := ChartTemplate.ref(key, raise_if_not_found=False)) and not values.get('active', True)`
                if tax.is_truthy() && !values.get("active").map(Value::is_truthy).unwrap_or(true) {
                    for id in super::util::ids_of_value(&tax) {
                        if let Some(id) = id.as_i64() {
                            default_inactive_tax_ids.push(Value::Int(id));
                        }
                    }
                }
            }

            let tax_model = recs.model("account.tax").with_context(vals! {"active_test": false});
            let check_domain = ret_value(
                tax_model
                    .call("_check_company_domain", &[rec_ids_value(&company.clone())?], &Object::new())
                    .await?,
                "_check_company_domain",
            )?;
            let mut domain: Vec<Value> = check_domain.as_slice().unwrap_or(&[]).to_vec();
            domain.push(v!(["type_tax_use", "=", "sale"]));
            domain.push(v!(["id", "not in", Value::from_vec(default_inactive_tax_ids)]));
            let taxes_to_toggle = tax_model.search(&Value::from_vec(domain), 0, None, None).await?;

            let company_key = company.id()?.as_i64().unwrap_or_default().to_string();
            let company_data = chart_template_data
                .get("res.company")
                .and_then(Value::as_object)
                .and_then(|companies| companies.get(&company_key))
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| OdooError::internal("_get_chart_template_data returned no entry for this company"))?;
            let default_sale_tax = ret_value(
                chart_template_model
                    .call(
                        "ref",
                        &[company_data.get("account_sale_tax_id").cloned().unwrap_or(Value::Bool(false)), Value::Null],
                        &vals! {"raise_if_not_found": Value::Null},
                    )
                    .await?,
                "ref",
            )?;
            let no_vat_tax = ret_records(
                company.call("_get_default_vat_disabled_tax", &[], &Object::new()).await?,
                "_get_default_vat_disabled_tax",
            )?;

            let vat_disabled = company.get("vat_disabled").await?;
            taxes_to_toggle
                .write(vals! {"active": Value::Bool(!vat_disabled.is_truthy())})
                .await?;
            let new_sale_tax = if vat_disabled.is_truthy() {
                no_vat_tax.clone()
            } else {
                super::util::recs_of_value(&default_sale_tax, &company, "account.tax")
            };
            company.set("account_sale_tax_id", super::util::id_or_false(&new_sale_tax)?).await?;
            no_vat_tax.set("active", vat_disabled).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_invoice_terms_html(self)` (company.py:546).
    pub async fn _compute_invoice_terms_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let candidates = recs
            .filtered(|company| {
                Box::pin(async move {
                    let terms_html = company.get("invoice_terms_html").await?;
                    let terms_type = company.get("terms_type").await?;
                    Ok(is_html_empty(terms_html.as_str()) && terms_type == v!("html"))
                })
            })
            .await?;
        for company in candidates.iter() {
            let country = company.recs("country_id").await?;
            let html = ret_value(
                recs.model("ir.qweb")
                    .call(
                        "_render",
                        &[
                            v!("account.account_default_terms_and_conditions"),
                            v!({
                                "company_name": company.get("name").await?,
                                "company_country": country.get("name").await?,
                            }),
                        ],
                        &vals! {"raise_if_not_found": false},
                    )
                    .await?,
                "_render",
            )?;
            if html.is_truthy() {
                company.set("invoice_terms_html", html).await?;
            }
        }
        Ok(Ret::None)
    }
}

// The user lock date computes (company.py:556-588); the body of each of them
// is the same call to `_get_user_lock_date`.

odoo_orm::method! {
    /// `_compute_user_fiscalyear_lock_date(self)` (company.py:556).
    pub async fn _compute_user_fiscalyear_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_user_lock_date(recs, args, kwargs, "fiscalyear_lock_date", "user_fiscalyear_lock_date").await
    }
}

odoo_orm::method! {
    /// `_compute_user_tax_lock_date(self)` (company.py:563).
    pub async fn _compute_user_tax_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_user_lock_date(recs, args, kwargs, "tax_lock_date", "user_tax_lock_date").await
    }
}

odoo_orm::method! {
    /// `_compute_user_sale_lock_date(self)` (company.py:570).
    pub async fn _compute_user_sale_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_user_lock_date(recs, args, kwargs, "sale_lock_date", "user_sale_lock_date").await
    }
}

odoo_orm::method! {
    /// `_compute_user_purchase_lock_date(self)` (company.py:577).
    pub async fn _compute_user_purchase_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_user_lock_date(recs, args, kwargs, "purchase_lock_date", "user_purchase_lock_date").await
    }
}

/// The shared body of the four soft user lock date computes (company.py:556-
/// 580): `company.user_<field>_date = company._get_user_lock_date('<field>',
/// ignore_exceptions)`.
async fn compute_user_lock_date(
    recs: &Records,
    args: &[Value],
    kwargs: &Object,
    soft_lock_date_field: &str,
    target_field: &str,
) -> OdooResult<Ret> {
    Params::new(args, kwargs).done()?;
    let ignore_exceptions = recs.env().context().get("ignore_exceptions").map(Value::is_truthy).unwrap_or(false);
    for company in recs.iter() {
        let lock_date = ret_value(
            company
                .call(
                    "_get_user_lock_date",
                    &[Value::from(soft_lock_date_field), Value::Bool(ignore_exceptions)],
                    &Object::new(),
                )
                .await?,
            "_get_user_lock_date",
        )?;
        company.set(target_field, lock_date).await?;
    }
    Ok(Ret::None)
}

odoo_orm::method! {
    /// `_compute_user_hard_lock_date(self)` (company.py:583): the hard lock
    /// date of the company or of one of its ancestors, whichever is latest.
    pub async fn _compute_user_hard_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let parents = company.with_context(vals! {"active_test": false}).sudo(true).recs("parent_ids").await?;
            // Python: `max(...)` — an empty generator is a ValueError
            if parents.is_empty() {
                return Err(OdooError::internal("max() arg is an empty sequence"));
            }
            let mut max_date = super::util::date_min();
            for parent in parents.iter() {
                let hard_lock_date = parent.get("hard_lock_date").await?;
                // `c.hard_lock_date or date.min`
                if let Some(date) = hard_lock_date.as_date() {
                    if date > max_date {
                        max_date = date;
                    }
                }
            }
            company.set("user_hard_lock_date", Value::Date(max_date)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_account_storno(self)` (company.py:591).
    pub async fn _compute_account_storno(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let code = company.recs("account_fiscal_country_id").await?.get("code").await?;
            let storno = code.as_str().map(|code| STORNO_MANDATORY_COUNTRIES.contains(&code)).unwrap_or(false);
            company.set("account_storno", Value::Bool(storno)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_display_account_storno(self)` (company.py:596).
    pub async fn _compute_display_account_storno(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let code = company.recs("account_fiscal_country_id").await?.get("code").await?;
            let display = code
                .as_str()
                .map(|code| STORNO_MANDATORY_COUNTRIES.contains(&code) || STORNO_OPTIONAL_COUNTRIES.contains(&code))
                .unwrap_or(false);
            company.set("display_account_storno", Value::Bool(display)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_qr_code(self)` (company.py:600).
    pub async fn _compute_qr_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_has_ledger(self)` (company.py:603).
    pub async fn _compute_has_ledger(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let count = recs.model("account.journal.group").search_count(&v!([]), Some(1)).await?;
        recs.set("has_ledger", Value::Bool(count != 0)).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_default_vat_disabled_tax(self)` (company.py:609): the default tax
    /// to be used as sale tax when the company is `vat_disabled`. Needs to be
    /// overridden by localisations.
    pub async fn _get_default_vat_disabled_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Records(recs.model("account.tax")))
    }
}

odoo_orm::method! {
    /// `_compute_company_vat_placeholder(self)` (company.py:1282).
    pub async fn _compute_company_vat_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let country = company.recs("country_id").await?;
            let fiscal_country = company.recs("account_fiscal_country_id").await?;
            let mut expected_vat = String::new();
            if !country.is_empty() || !fiscal_country.is_empty() {
                let code = if country.get("code").await?.is_truthy() {
                    country.get("code").await?.to_string()
                } else {
                    fiscal_country.get("code").await?.to_string()
                };
                expected_vat = ref_vat(&code.to_lowercase()).unwrap_or("").to_string();
            }
            // `self.env._(expected_vat or '')` — the environment translation
            let source: &str = if expected_vat.is_empty() { "" } else { expected_vat.as_str() };
            let translated = recs.env().translate(source).await?;
            company.set("company_vat_placeholder", translated).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The `company_default_for` hook bodies (base/models/res_company.py:19-57);
// the entry file wires them into the company-dependent fields of the class.
// ---------------------------------------------------------------------------

/// `_compute_from_ir_default(self)` (res_company.py:21): the compute of a
/// `company_default_for` field — the `ir.default` fallback of the target
/// field, for every company of ``recs`` (an empty many2one fallback becomes
/// an empty recordset).
///
/// The Python closure captures `fname` / `target_model` / `target_fname`; the
/// port passes them explicitly.
pub(crate) async fn compute_from_ir_default(
    recs: &Records,
    fname: &str,
    target_model: &str,
    target_fname: &str,
) -> OdooResult<()> {
    // model = self.env[target_model]
    // field = model._fields[target_fname]
    let model_class = recs.env().registry().get_model(target_model)?;
    let field = model_class.get_field(target_fname)?.clone();
    for company in recs.iter() {
        // default = field.get_company_dependent_fallback(model.with_company(company))
        let model = recs.model(target_model).with_company(&company).await?;
        let default = field.get_company_dependent_fallback(&model).await?;
        // if field.type == 'many2one':
        //     default = default.exists()
        let default = if field.ty == odoo_orm::fields::FieldType::Many2one {
            let comodel = recs.env().model(field.comodel().unwrap_or(target_model));
            let existing = comodel.browse(super::util::ids_of_value(&default)).exists().await?;
            // `company[fname] = default` — the ids of the existing records
            // (an empty recordset writes `False`, like the Python assignment)
            rec_ids_value(&existing)?
        } else {
            default
        };
        company.set(fname, default).await?;
    }
    Ok(())
}

/// `_inverse_to_ir_default(self)` (res_company.py:30): the inverse of a
/// `company_default_for` field — write the value back to `ir.default` as
/// superuser (guarding against invalidation).
pub(crate) async fn inverse_to_ir_default(
    recs: &Records,
    fname: &str,
    target_model: &str,
    target_fname: &str,
) -> OdooResult<()> {
    // guard against invalidation
    // company_defaults = {company: self._fields[fname].convert_to_cache(company[fname], company)
    //                     for company in self}
    let field = recs.class().get_field(fname)?.clone();
    let mut company_defaults: Vec<(Id, Value)> = Vec::new();
    for company in recs.iter() {
        let value = company.get(fname).await?;
        let cached = field.convert_to_cache(&value, &company, false).await?;
        company_defaults.push((company.id()?, cached));
    }
    for (company_id, cached) in company_defaults {
        // self.env['ir.default'].with_user(SUPERUSER_ID).set(target_model, target_fname,
        //         company_defaults[company], company_id=company.id)
        recs.model("ir.default")
            .sudo(true)
            .call(
                "set",
                &[Value::from(target_model), Value::from(target_fname), cached],
                &vals! {"company_id": company_id.to_value()},
            )
            .await?;
    }
    Ok(())
}

/// `_compute_sql_ir_default(self, table)` (res_company.py:36): the SQL
/// expression of a `company_default_for` field — a `jsonb` lookup of the
/// per-company defaults, joined on the comodel for a many2one.
///
/// The fallback machinery is in place; the company snapshot comes from
/// `res.company._cached_data()` (the base addon's `res.company`, not ported
/// yet).
pub(crate) async fn compute_sql_ir_default(
    recs: &Records,
    table: &TableSQL,
    fname: &str,
    target_model: &str,
    target_fname: &str,
) -> OdooResult<odoo_tools::sql::SQL> {
    let _ = (recs, table, fname, target_model, target_fname);
    todo!("TODO(port): res_company.py:40 needs res.company._cached_data (the base addon's res.company cache) and the Json(data) SQL parameter")
}
