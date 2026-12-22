//! Port of the methods of `AccountFiscalPosition`
//! (`odoo/addons/account/models/partner.py` lines 83-331): the compute
//! methods of the fiscal positions, the foreign-vat constraints, the tax /
//! account mapping lookups (`map_tax` / `map_account`), the fiscal-position
//! selection (`_get_fiscal_position` and its matching validators) and the two
//! actions.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{db_id, i64_of, id_or_false, ids_of_value, rec_ids_value, recs_of_value, ret_value};

/// The markers standing for the validation closures of
/// `_get_fpos_validation_functions` (a list of Python closures cannot travel
/// through the dynamic-call convention; see the status file).
const VALIDATION_FUNCTIONS: [&str; 5] = ["vat_required", "zip", "state", "country", "country_group"];

/// Pop `self.env.cr.cache['auto_apply_fpos']` — the request cache
/// `_get_fiscal_position` fills (partner.py:226).
pub(crate) fn clear_auto_apply_cache(recs: &Records) {
    let cache = recs.env().cr().cache.clone();
    let mut guard = match cache.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    guard.remove("auto_apply_fpos");
}

method! {
    /// `_compute_is_domestic(self)` (partner.py:84),
    /// `@api.depends('company_id.domestic_fiscal_position_id')`.
    pub async fn _compute_is_domestic(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for position in recs.iter() {
            let company = position.recs("company_id").await?;
            let domestic = company.recs("domestic_fiscal_position_id").await?;
            // position.is_domestic = position == position.company_id.domestic_fiscal_position_id
            position.set("is_domestic", Value::Bool(position == domestic)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_states_count(self)` (partner.py:88).
    pub async fn _compute_states_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for position in recs.iter() {
            let country = position.recs("country_id").await?;
            let states = country.recs("state_ids").await?;
            position.set("states_count", Value::from(states.len() as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_foreign_vat_header_mode(self)` (partner.py:93),
    /// `@api.depends('foreign_vat', 'country_id')`.
    pub async fn _compute_foreign_vat_header_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for fiscal_position in recs.iter() {
            let foreign_vat = fiscal_position.get("foreign_vat").await?;
            let country = fiscal_position.recs("country_id").await?;
            // self.env['account.tax'].search([('country_id', '=', ...)], limit=1) — truthiness
            let has_tax = if country.is_empty() {
                false
            } else {
                let domain = v!([v!(["country_id", "=", id_or_false(&country)?])]);
                !recs.model("account.tax").search(&domain, 0, Some(1), None).await?.is_empty()
            };
            if !foreign_vat.is_truthy() || country.is_empty() || has_tax {
                fiscal_position.set("foreign_vat_header_mode", Value::Bool(false)).await?;
            } else {
                let template_code = ret_value(
                    recs.model("account.chart.template")
                        .call("_guess_chart_template", &[id_or_false(&country)?], &Object::new())
                        .await?,
                    "account.chart.template._guess_chart_template",
                )?;
                let mapping = super::call_object(
                    &recs.model("account.chart.template"),
                    "_get_chart_template_mapping",
                    &[],
                    &Object::new(),
                )
                .await?;
                let template = mapping
                    .get(&template_code.to_string())
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: unknown chart template code"))?;
                let module = template
                    .get("module")
                    .map(Value::to_string)
                    .ok_or_else(|| OdooError::internal("KeyError: 'module'"))?;
                let installed = ret_value(
                    recs.model("ir.module.module").call("_installed", &[], &Object::new()).await?,
                    "ir.module.module._installed",
                )?;
                let installed = module_name_installed(&installed, &module);
                // 'no_template' kept for compatibility in stable. To remove in master
                let mode = if installed { "templates_found" } else { "no_template" };
                fiscal_position.set("foreign_vat_header_mode", v!(mode)).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// `template['module'] in self.env['ir.module.module']._installed()`: whether
/// the module name is in the installed list.
fn module_name_installed(installed: &Value, module: &str) -> bool {
    installed
        .as_slice()
        .unwrap_or_default()
        .iter()
        .any(|name| name.as_str() == Some(module))
}

method! {
    /// `_compute_tax_map(self)` (partner.py:108), `@api.depends('tax_ids')`:
    /// `{src_tax.id: [dest_tax.id, ...]}` — the port's Json keys are strings
    /// (see the status file).
    pub async fn _compute_tax_map(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for position in recs.iter() {
            // tax_map = defaultdict(list)
            let mut tax_map: Vec<(i64, Vec<i64>)> = Vec::new();
            let taxes = position.recs("tax_ids").await?;
            for dest_tax in taxes.iter() {
                let dest_id = db_id(&dest_tax.id()?)?;
                let src_taxes = dest_tax.recs("original_tax_ids").await?;
                for src_tax in src_taxes.iter() {
                    let src_id = db_id(&src_tax.id()?)?;
                    match tax_map.iter_mut().find(|(key, _)| *key == src_id) {
                        Some((_, dests)) => dests.push(dest_id),
                        None => tax_map.push((src_id, vec![dest_id])),
                    }
                }
            }
            // position.tax_map = dict(tax_map)
            let mut object = Object::new();
            for (src, dests) in tax_map {
                let dests: Vec<Value> = dests.into_iter().map(Value::Int).collect();
                object.insert(src.to_string(), Value::from_vec(dests));
            }
            position.set("tax_map", Value::Object(object)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_account_map(self)` (partner.py:117),
    /// `@api.depends('account_ids.account_src_id', 'account_ids.account_dest_id')`:
    /// `{al.account_src_id.id: al.account_dest_id.id}` — string keys, as above.
    pub async fn _compute_account_map(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for position in recs.iter() {
            let mut account_map = Object::new();
            let lines = position.recs("account_ids").await?;
            for line in lines.iter() {
                let src = line.recs("account_src_id").await?;
                let dest = line.recs("account_dest_id").await?;
                account_map.insert(db_id(&src.id()?)?.to_string(), Value::Int(db_id(&dest.id()?)?));
            }
            position.set("account_map", Value::Object(account_map)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_zip(self)` (partner.py:122), `@api.constrains('zip_from', 'zip_to')`.
    pub async fn _check_zip(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for position in recs.iter() {
            let zip_from = position.get("zip_from").await?;
            let zip_to = position.get("zip_to").await?;
            let from_truthy = zip_from.is_truthy();
            let to_truthy = zip_to.is_truthy();
            // bool(zip_from) != bool(zip_to) or zip_from > zip_to
            let violation = (from_truthy != to_truthy)
                || (from_truthy && to_truthy && zip_from.as_str().unwrap_or_default() > zip_to.as_str().unwrap_or_default());
            if violation {
                return Err(OdooError::validation(
                    "Invalid \"Zip Range\", You have to configure both \"From\" and \"To\" values for the zip range and \"To\" should be greater than \"From\".",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_foreign_vat_country(self)` (partner.py:128),
    /// `@api.constrains('country_id', 'country_group_id', 'state_ids', 'foreign_vat')`.
    pub async fn _validate_foreign_vat_country(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let foreign_vat = record.get("foreign_vat").await?;
            if foreign_vat.is_truthy() {
                let country = record.recs("country_id").await?;
                if country.is_empty() {
                    return Err(OdooError::validation(
                        "The country of the foreign Tax ID could not be detected. Please assign a country to the fiscal position.",
                    ));
                }
                let company = record.recs("company_id").await?;
                let fiscal_country = company.recs("account_fiscal_country_id").await?;
                if country == fiscal_country {
                    let states = record.recs("state_ids").await?;
                    if states.is_empty() {
                        let fiscal_states = fiscal_country.recs("state_ids").await?;
                        if !fiscal_states.is_empty() {
                            return Err(OdooError::validation(
                                "You cannot create a fiscal position with a foreign Tax ID within your fiscal country without assigning it a state.",
                            ));
                        }
                    }
                }
                let group = record.recs("country_group_id").await?;
                if !group.is_empty() && !country.is_empty() {
                    let group_countries = group.recs("country_ids").await?;
                    if !group_countries.contains(&country)? {
                        return Err(OdooError::validation(
                            "You cannot create a fiscal position with a country outside of the selected country group.",
                        ));
                    }
                }

                // similar_fpos_count = self.env['account.fiscal.position'].search_count([
                //     *self.env['account.fiscal.position']._check_company_domain(record.company_id),
                //     ('foreign_vat', 'not in', (False, record.foreign_vat)),
                //     ('id', '!=', record.id),
                //     ('country_id', '=', record.country_id.id),
                // ])
                let company_domain = ret_value(
                    recs.model("account.fiscal.position")
                        .call("_check_company_domain", &[rec_ids_value(&company)?], &Object::new())
                        .await?,
                    "account.fiscal.position._check_company_domain",
                )?;
                let mut domain: Vec<Value> = company_domain.as_slice().unwrap_or_default().to_vec();
                domain.push(v!(["foreign_vat", "not in", v!([false, foreign_vat])]));
                domain.push(v!(["id", "!=", Value::Int(db_id(&record.id()?)?)]));
                domain.push(v!(["country_id", "=", id_or_false(&country)?]));
                let similar_fpos_count = recs
                    .model("account.fiscal.position")
                    .search_count(&Value::from_vec(domain), None)
                    .await?;
                if similar_fpos_count > 0 {
                    return Err(OdooError::validation(
                        "A fiscal position with a foreign Tax ID already exists in this country.",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_foreign_vat(self)` (partner.py:151),
    /// `@api.onchange('country_id', 'foreign_vat')`.
    pub async fn _onchange_foreign_vat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let country = recs.recs("country_id").await?;
        let foreign_vat = recs.get("foreign_vat").await?;
        // self.foreign_vat, _country_code = self.env['res.partner']._run_vat_checks(
        //     self.country_id, self.foreign_vat, validation=False)
        let mut check_kwargs = Object::new();
        check_kwargs.insert("validation".into(), v!(false));
        let result = ret_value(
            recs.model("res.partner")
                .call("_run_vat_checks", &[rec_ids_value(&country)?, foreign_vat], &check_kwargs)
                .await?,
            "res.partner._run_vat_checks",
        )?;
        let vat = result
            .as_slice()
            .and_then(|parts| parts.first().cloned())
            .unwrap_or(Value::Bool(false));
        recs.set("foreign_vat", vat).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_foreign_vat(self)` (partner.py:154).
    pub async fn _inverse_foreign_vat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let foreign_vat = record.get("foreign_vat").await?;
            if !foreign_vat.is_truthy() {
                continue;
            }
            let country = record.recs("country_id").await?;
            if !country.is_empty() {
                // fp_label = _("fiscal position [%s]", record.name)
                let name = record.get("name").await?.to_string();
                let fp_label = format!("fiscal position [{name}]");
                let mut check_kwargs = Object::new();
                check_kwargs.insert("partner_name".into(), v!(fp_label));
                let result = ret_value(
                    recs.model("res.partner")
                        .call("_run_vat_checks", &[rec_ids_value(&country)?, foreign_vat], &check_kwargs)
                        .await?,
                    "res.partner._run_vat_checks",
                )?;
                let vat = result
                    .as_slice()
                    .and_then(|parts| parts.first().cloned())
                    .unwrap_or(Value::Bool(false));
                record.set("foreign_vat", vat).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `map_tax(self, taxes)` (partner.py:163): the taxes an invoice should
    /// use, mapped through the fiscal position.
    pub async fn map_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let taxes_value: Value = p.get("taxes", Value::Bool(false))?;
        p.done()?;
        let taxes = recs_of_value(&taxes_value, recs, "account.tax");
        if recs.is_empty() {
            return Ok(Ret::Records(taxes));
        }
        recs.ensure_one()?;
        // tax_map = self.tax_map or {}
        let tax_map_value = recs.get("tax_map").await?;
        let empty = Object::new();
        let tax_map = tax_map_value.as_object().unwrap_or(&empty);
        let mut mapped_ids: Vec<i64> = Vec::new();
        for tax in taxes.iter() {
            let tax_id = db_id(&tax.id()?)?;
            // unique(...): the first occurrence wins
            let candidates: Vec<i64> = match tax_map.get(&tax_id.to_string()) {
                Some(value) => ids_of_value(value).into_iter().filter_map(|id| id.as_i64()).collect(),
                // If not in tax_map, a tax is mapped to itself if it has 'self'
                // as fiscal position or it has no fiscal position. Else it's removed.
                None => {
                    let fiscal_position_ids = tax.recs("fiscal_position_ids").await?;
                    if fiscal_position_ids.contains(recs)? || fiscal_position_ids.is_empty() {
                        vec![tax_id]
                    } else {
                        vec![]
                    }
                }
            };
            for candidate in candidates {
                if !mapped_ids.contains(&candidate) {
                    mapped_ids.push(candidate);
                }
            }
        }
        Ok(recs.model("account.tax").browse(mapped_ids).into())
    }
}

method! {
    /// `map_account(self, account)` (partner.py:179).
    pub async fn map_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let account_value: Value = p.get("account", Value::Bool(false))?;
        p.done()?;
        let account = recs_of_value(&account_value, recs, "account.account");
        let account_id = if account.is_empty() { Value::Bool(false) } else { Value::Int(db_id(&account.id()?)?) };
        // (self.account_map or {}).get(str(account.id), account.id)
        let account_map_value = recs.get("account_map").await?;
        let empty = Object::new();
        let account_map = account_map_value.as_object().unwrap_or(&empty);
        let mapped = match account.id().ok().and_then(|id| db_id(&id).ok()).map(|id| id.to_string()).and_then(|key| account_map.get(&key).cloned()) {
            Some(value) => value,
            None => account_id,
        };
        Ok(recs.model("account.account").browse(ids_of_value(&mapped)).into())
    }
}

method! {
    /// `_onchange_country_id(self)` (partner.py:183), `@api.onchange('country_id')`.
    pub async fn _onchange_country_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let country = recs.recs("country_id").await?;
        if !country.is_empty() {
            // self.zip_from = self.zip_to = False
            recs.set("zip_from", Value::Bool(false)).await?;
            recs.set("zip_to", Value::Bool(false)).await?;
            recs.set("state_ids", v!([v!([5])])).await?; // [(5,)]
            let states = country.recs("state_ids").await?;
            recs.set("states_count", Value::from(states.len() as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_country_group_id(self)` (partner.py:190),
    /// `@api.onchange('country_group_id')`.
    pub async fn _onchange_country_group_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let group = recs.recs("country_group_id").await?;
        if !group.is_empty() {
            recs.set("zip_from", Value::Bool(false)).await?;
            recs.set("zip_to", Value::Bool(false)).await?;
            recs.set("state_ids", v!([v!([5])])).await?; // [(5,)]
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_convert_zip_values(self, zip_from='', zip_to='')` (partner.py:196),
    /// `@api.model`: left-pad the numeric zip values to the same length.
    pub async fn _convert_zip_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut zip_from: String = p.get("zip_from", String::new())?;
        let mut zip_to: String = p.get("zip_to", String::new())?;
        p.done()?;
        // if zip_from and zip_to
        if !zip_from.is_empty() && !zip_to.is_empty() {
            let max_length = zip_from.chars().count().max(zip_to.chars().count());
            // zip.isdigit(): rjust(max_length, '0')
            if zip_from.chars().all(|c| c.is_numeric()) {
                zip_from = format!("{zip_from:0>max_length$}");
            }
            if zip_to.chars().all(|c| c.is_numeric()) {
                zip_to = format!("{zip_to:0>max_length$}");
            }
        }
        Ok(Ret::Value(Value::Tuple(vec![Value::from(zip_from), Value::from(zip_to)])))
    }
}

method! {
    /// `create(self, vals_list)` (partner.py:206), `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        clear_auto_apply_cache(recs);
        let mut new_vals_list = Vec::with_capacity(vals_list.len());
        for vals in vals_list {
            let mut vals = vals;
            let zip_from = vals.as_object().and_then(|object| object.get("zip_from").cloned());
            let zip_to = vals.as_object().and_then(|object| object.get("zip_to").cloned());
            // if zip_from and zip_to: vals['zip_from'], vals['zip_to'] = self._convert_zip_values(...)
            if zip_from.as_ref().is_some_and(Value::is_truthy) && zip_to.as_ref().is_some_and(Value::is_truthy) {
                let converted = ret_value(
                    recs.call(
                        "_convert_zip_values",
                        &[zip_from.unwrap_or(Value::Bool(false)), zip_to.unwrap_or(Value::Bool(false))],
                        &Object::new(),
                    )
                    .await?,
                    "account.fiscal.position._convert_zip_values",
                )?;
                let parts = converted.as_slice().unwrap_or_default().to_vec();
                if let Some(object) = vals.as_object_mut() {
                    if let (Some(from), Some(to)) = (parts.first(), parts.get(1)) {
                        object.insert("zip_from".into(), from.clone());
                        object.insert("zip_to".into(), to.clone());
                    }
                }
            }
            new_vals_list.push(vals);
        }
        cx.call_super(recs, &[Value::from_vec(new_vals_list)], kwargs).await
    }
}

method! {
    /// `write(self, vals)` (partner.py:215).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        clear_auto_apply_cache(recs);
        let zip_from = vals.get("zip_from").cloned();
        let zip_to = vals.get("zip_to").cloned();
        if zip_from.as_ref().is_some_and(Value::is_truthy) || zip_to.as_ref().is_some_and(Value::is_truthy) {
            for rec in recs.iter() {
                let current_from = rec.get("zip_from").await?;
                let current_to = rec.get("zip_to").await?;
                let from = match &zip_from {
                    Some(value) if value.is_truthy() => value.clone(),
                    _ => current_from,
                };
                let to = match &zip_to {
                    Some(value) if value.is_truthy() => value.clone(),
                    _ => current_to,
                };
                let converted = ret_value(
                    rec.call("_convert_zip_values", &[from, to], &Object::new()).await?,
                    "account.fiscal.position._convert_zip_values",
                )?;
                let parts = converted.as_slice().unwrap_or_default().to_vec();
                if let (Some(from), Some(to)) = (parts.first(), parts.get(1)) {
                    vals.insert("zip_from".into(), from.clone());
                    vals.insert("zip_to".into(), to.clone());
                }
            }
        }
        // return super(AccountFiscalPosition, self).write(vals)
        cx.call_super(recs, &[Value::Object(vals)], kwargs).await
    }
}

method! {
    /// `_clear_auto_apply_cache(self)` (partner.py:225),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _clear_auto_apply_cache(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        clear_auto_apply_cache(recs);
        Ok(Ret::None)
    }
}

method! {
    /// `_get_first_matching_fpos(self, partner)` (partner.py:228): the first
    /// fiscal position (company specific first, then sequence) validating
    /// against the partner.
    pub async fn _get_first_matching_fpos(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_value: Value = p.get("partner", Value::Bool(false))?;
        p.done()?;
        let partner = recs_of_value(&partner_value, recs, "res.partner");
        // sorted_fpos = self.sorted(key=lambda f: (-len(f.company_id.sudo().parent_ids), f.sequence))
        let sorted_fpos = recs
            .sorted_by(
                |fpos| async move {
                    let company = fpos.recs("company_id").await?.sudo(true);
                    let parent_ids = company.recs("parent_ids").await?;
                    let sequence = i64_of(&fpos.get("sequence").await?, "f.sequence")?;
                    // Python: (-len(parent_ids), sequence)
                    Ok(Value::Tuple(vec![Value::from(-(parent_ids.len() as i64)), Value::from(sequence)]))
                },
                false,
            )
            .await?;
        let validation_functions = ret_value(
            recs.call("_get_fpos_validation_functions", &[], &Object::new()).await?,
            "account.fiscal.position._get_fpos_validation_functions",
        )?;
        let validation_functions: Vec<String> = validation_functions
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect();
        let env_company = recs.env().company().await?;
        for fpos in sorted_fpos.iter() {
            let mut all = true;
            for name in &validation_functions {
                // if all(fn(fpos) for fn in validation_functions)
                let ok = match name.as_str() {
                    "vat_required" => validate_vat_required(&partner, &env_company, &fpos).await?,
                    "zip" => validate_zip(&partner, &fpos).await?,
                    "state" => validate_state(&partner, &fpos).await?,
                    "country" => validate_country(&partner, &fpos).await?,
                    "country_group" => validate_country_group(&partner, &fpos).await?,
                    _ => return Err(OdooError::internal(format!("unknown fiscal position validator {name}"))),
                };
                if !ok {
                    all = false;
                    break;
                }
            }
            if all {
                return Ok(fpos.into());
            }
        }
        Ok(recs.model("account.fiscal.position").into())
    }
}

method! {
    /// `_get_fpos_validation_functions(self, partner)` (partner.py:236):
    /// returns a list of functions to validate fiscal positions against a
    /// partner.
    ///
    /// Python returns closures; the port returns their markers (see
    /// [`VALIDATION_FUNCTIONS`] and the status file) and
    /// [`_get_first_matching_fpos`] dispatches on them.
    pub async fn _get_fpos_validation_functions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let functions: Vec<Value> = VALIDATION_FUNCTIONS.iter().map(|name| Value::from(*name)).collect();
        Ok(Ret::Value(Value::from_vec(functions)))
    }
}

/// `lambda fpos: not fpos.vat_required or partner._get_vat_required_valid(company=self.env.company)`
/// (partner.py:241).
async fn validate_vat_required(partner: &Records, env_company: &Records, fpos: &Records) -> OdooResult<bool> {
    if !fpos.get("vat_required").await?.is_truthy() {
        return Ok(true);
    }
    let mut kwargs = Object::new();
    kwargs.insert("company".into(), rec_ids_value(env_company)?);
    Ok(ret_value(
        partner.call("_get_vat_required_valid", &[], &kwargs).await?,
        "res.partner._get_vat_required_valid",
    )?
    .is_truthy())
}

/// `lambda fpos: not (fpos.zip_from and fpos.zip_to) or (partner.zip and (fpos.zip_from <= partner.zip <= fpos.zip_to))`
/// (partner.py:245).
async fn validate_zip(partner: &Records, fpos: &Records) -> OdooResult<bool> {
    let zip_from = fpos.get("zip_from").await?;
    let zip_to = fpos.get("zip_to").await?;
    if zip_from.is_truthy() && zip_to.is_truthy() {
        let partner_zip = partner.get("zip").await?;
        if !partner_zip.is_truthy() {
            return Ok(false);
        }
        let from = zip_from.as_str().unwrap_or_default();
        let to = zip_to.as_str().unwrap_or_default();
        let zip = partner_zip.as_str().unwrap_or_default();
        return Ok(from <= zip && zip <= to);
    }
    Ok(true)
}

/// `lambda fpos: not fpos.state_ids or (partner.state_id in fpos.state_ids)`
/// (partner.py:250).
async fn validate_state(partner: &Records, fpos: &Records) -> OdooResult<bool> {
    let states = fpos.recs("state_ids").await?;
    if states.is_empty() {
        return Ok(true);
    }
    let state = partner.recs("state_id").await?;
    Ok(states.contains(&state)?)
}

/// `lambda fpos: not fpos.country_id or (partner.country_id == fpos.country_id)`
/// (partner.py:255).
async fn validate_country(partner: &Records, fpos: &Records) -> OdooResult<bool> {
    let fpos_country = fpos.recs("country_id").await?;
    if fpos_country.is_empty() {
        return Ok(true);
    }
    let partner_country = partner.recs("country_id").await?;
    Ok(partner_country == fpos_country)
}

/// `lambda fpos: not fpos.country_group_id or (partner.country_id in
/// fpos.country_group_id.country_ids and (not partner.state_id or
/// partner.state_id not in fpos.country_group_id.exclude_state_ids))`
/// (partner.py:260).
async fn validate_country_group(partner: &Records, fpos: &Records) -> OdooResult<bool> {
    let group = fpos.recs("country_group_id").await?;
    if group.is_empty() {
        return Ok(true);
    }
    let partner_country = partner.recs("country_id").await?;
    if !group.recs("country_ids").await?.contains(&partner_country)? {
        return Ok(false);
    }
    let partner_state = partner.recs("state_id").await?;
    if partner_state.is_empty() {
        return Ok(true);
    }
    Ok(!group.recs("exclude_state_ids").await?.contains(&partner_state)?)
}

method! {
    /// `_get_fiscal_position(self, partner, delivery=None)` (partner.py:268),
    /// `@api.model`: the fiscal position found (recordset).
    pub async fn _get_fiscal_position(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_value: Value = p.get("partner", Value::Bool(false))?;
        let delivery_value: Value = p.opt("delivery")?.unwrap_or(Value::Bool(false));
        p.done()?;
        let partner = recs_of_value(&partner_value, recs, "res.partner");
        if partner.is_empty() {
            return Ok(recs.model("account.fiscal.position").into());
        }

        let company = recs.env().company().await?;
        let mut intra_eu = false;
        let mut vat_exclusion = false;
        let company_has_vat = company.get("has_vat").await?.is_truthy();
        let partner_has_vat = partner.get("has_vat").await?.is_truthy();
        if company_has_vat && partner_has_vat {
            // eu_country_codes = set(self.env.ref('base.europe').country_ids.mapped('code'))
            let europe = recs.env().ref_("base.europe", true).await?;
            let mut eu_country_codes: Vec<String> = Vec::new();
            if let Some(europe) = europe {
                for code in europe.recs("country_ids").await?.mapped("code").await? {
                    let code = code.to_string();
                    if !eu_country_codes.contains(&code) {
                        eu_country_codes.push(code);
                    }
                }
            }
            let company_vat_prefix = vat_prefix(&company.get("vat").await?);
            let partner_vat_prefix = vat_prefix(&partner.get("vat").await?);
            intra_eu =
                eu_country_codes.contains(&company_vat_prefix) && eu_country_codes.contains(&partner_vat_prefix);
            vat_exclusion = company_vat_prefix == partner_vat_prefix;
        }

        // If company and partner have the same vat prefix (and are both within
        // the EU), use invoicing
        let mut delivery = if delivery_value.is_truthy() {
            recs_of_value(&delivery_value, recs, "res.partner")
        } else {
            partner.browse(())
        };
        let partner_country = partner.recs("country_id").await?;
        let company_country = company.recs("country_id").await?;
        if delivery.is_empty() || (intra_eu && vat_exclusion && partner_country == company_country) {
            delivery = partner.clone();
        }

        // partner manually set fiscal position always win
        let delivery_position = delivery.with_company(&company).await?.recs("property_account_position_id").await?;
        let partner_position = partner.with_company(&company).await?.recs("property_account_position_id").await?;
        let manual_fiscal_position = if !delivery_position.is_empty() { delivery_position } else { partner_position };
        if !manual_fiscal_position.is_empty() {
            return Ok(manual_fiscal_position.into());
        }

        if partner_country.is_empty() {
            return Ok(recs.model("account.fiscal.position").into());
        }

        // cache = self.env.cr.cache.setdefault('auto_apply_fpos', {})
        // {company: auto_apply_fpos_ids} — the port keys it by the company id
        let cache_key = "auto_apply_fpos";
        let company_key = db_id(&company.id()?)?.to_string();
        let cr = recs.env().cr();
        let cached = {
            let cache = cr.cache.lock().map_err(|_| OdooError::internal("the cursor cache is poisoned"))?;
            cache
                .get(cache_key)
                .and_then(|value| value.as_object())
                .and_then(|object| object.get(&company_key))
                .cloned()
        };
        let ids: Vec<i64> = match cached {
            Some(value) => ids_of_value(&value).into_iter().filter_map(|id| id.as_i64()).collect(),
            None => {
                let check_domain = ret_value(
                    recs.call("_check_company_domain", &[rec_ids_value(&company)?], &Object::new()).await?,
                    "account.fiscal.position._check_company_domain",
                )?;
                let mut domain: Vec<Value> = check_domain.as_slice().unwrap_or_default().to_vec();
                domain.push(v!(["auto_apply", "=", true]));
                let found = recs.search(&Value::from_vec(domain), 0, None, None).await?;
                let found_value = rec_ids_value(&found)?;
                {
                    let mut cache = cr.cache.lock().map_err(|_| OdooError::internal("the cursor cache is poisoned"))?;
                    let object = match cache.get_mut(cache_key) {
                        Some(Value::Object(object)) => object,
                        _ => {
                            cache.insert(cache_key.to_string(), Value::Object(Object::new()));
                            match cache.get_mut(cache_key) {
                                Some(Value::Object(object)) => object,
                                _ => return Err(OdooError::internal("the cursor cache entry is not an object")),
                            }
                        }
                    };
                    object.insert(company_key, found_value.clone());
                }
                ids_of_value(&found_value).into_iter().filter_map(|id| id.as_i64()).collect()
            }
        };
        let all_auto_apply_fpos = recs.browse(ids);
        Ok(all_auto_apply_fpos
            .call("_get_first_matching_fpos", &[rec_ids_value(&delivery)?], &Object::new())
            .await?)
    }
}

/// `vat[:2]` — the first two characters of a VAT number (an empty string when
/// falsy).
fn vat_prefix(vat: &Value) -> String {
    vat.as_str().map(|vat| vat.chars().take(2).collect()).unwrap_or_default()
}

method! {
    /// `action_open_related_taxes(self)` (partner.py:304).
    pub async fn action_open_related_taxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let list_view = recs.env().ref_("account.account_tax_fiscal_position_view_tree", false).await?;
        let company_id = recs.recs("company_id").await?;
        let company_domain = ret_value(
            recs.model("account.tax")
                .call("_check_company_domain", &[rec_ids_value(&company_id)?], &Object::new())
                .await?,
            "account.tax._check_company_domain",
        )?;
        let tax_ids = recs.recs("tax_ids").await?;
        let mut domain: Vec<Value> = company_domain.as_slice().unwrap_or_default().to_vec();
        domain.push(v!("|"));
        domain.push(v!(["id", "in", rec_ids_value(&tax_ids)?]));
        domain.push(v!(["fiscal_position_ids", "=", false]));

        // 'name': self.env._("%s taxes", self.display_name)
        let display_name = recs.get("display_name").await?.to_string();
        let list_view_id = match &list_view {
            Some(view) => Value::Int(db_id(&view.id()?)?),
            None => Value::Bool(false),
        };
        let mut context = Object::new();
        context.insert("active_test".into(), v!(false));
        let mut action = Object::new();
        action.insert("type".into(), v!("ir.actions.act_window"));
        action.insert("name".into(), format!("{display_name} taxes").into());
        action.insert("res_model".into(), v!("account.tax"));
        action.insert(
            "views".into(),
            Value::from_vec(vec![v!([list_view_id, "list"]), v!([Value::Bool(false), "form"])]),
        );
        action.insert("domain".into(), Value::from_vec(domain));
        action.insert("context".into(), Value::Object(context));
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `action_create_foreign_taxes(self)` (partner.py:321).
    pub async fn action_create_foreign_taxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let is_admin = recs.env().is_admin().await?;
        let has_group = ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("account.group_account_manager")], &Object::new())
                .await?,
            "res.users.has_group",
        )?
        .is_truthy();
        if !(is_admin || has_group) {
            return Err(OdooError::access("Only Accounting managers can create foreign taxes."));
        }
        recs.ensure_one()?;
        let country = recs.recs("country_id").await?;
        let company_id = recs.recs("company_id").await?;
        let template_code = ret_value(
            recs.model("account.chart.template")
                .call("_guess_chart_template", &[id_or_false(&country)?], &Object::new())
                .await?,
            "account.chart.template._guess_chart_template",
        )?;
        let mapping = super::call_object(
            &recs.model("account.chart.template"),
            "_get_chart_template_mapping",
            &[],
            &Object::new(),
        )
        .await?;
        let template = mapping
            .get(&template_code.to_string())
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: unknown chart template code"))?;
        let module = template
            .get("module")
            .map(Value::to_string)
            .ok_or_else(|| OdooError::internal("KeyError: 'module'"))?;
        let installed = ret_value(
            recs.model("ir.module.module").call("_installed", &[], &Object::new()).await?,
            "ir.module.module._installed",
        )?;
        if !module_name_installed(&installed, &module) {
            let localization_module = recs
                .model("ir.module.module")
                .search(&v!([v!(["name", "=", module])]), 0, None, None)
                .await?;
            localization_module.sudo(true).call("button_immediate_install", &[], &Object::new()).await?;
        }
        // self.env["account.chart.template"]._instantiate_foreign_taxes(self.country_id, self.company_id)
        let created = super::call_object(
            &recs.model("account.chart.template"),
            "_instantiate_foreign_taxes",
            &[id_or_false(&country)?, rec_ids_value(&company_id)?],
            &Object::new(),
        )
        .await?;
        // created_records.get('account.tax', self.env['account.tax']).fiscal_position_ids += self
        let taxes = match created.get("account.tax") {
            Some(value) if value.is_truthy() => recs_of_value(value, recs, "account.tax"),
            _ => recs.model("account.tax"),
        };
        let with_self = taxes.concat_one(recs)?;
        taxes.set("fiscal_position_ids", rec_ids_value(&with_self)?).await?;
        Ok(Ret::None)
    }
}
