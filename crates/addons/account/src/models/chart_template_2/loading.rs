//! Port of the chart-template loading entry points of
//! `AccountChartTemplate` (`odoo/addons/account/models/chart_template.py`
//! lines 174-300 and 1405-1427): `try_loading`, `_load`, `_install_demo` and
//! `_load_pre_defined_data`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_value, field_or_false, filtered_vals, into_value, ids_of_value, rec_ids_value, recs_of_value, ret_object, TEMPLATE_MODELS};

// ---------------------------------------------------------------------------
// `try_loading` (chart_template.py:174).
// ---------------------------------------------------------------------------

method! {
    /// `try_loading(self, template_code, company, install_demo=False, force_create=True)`
    /// (chart_template.py:174).
    ///
    /// Check if the chart template can be loaded then proceeds installing it.
    ///
    /// :param template_code: code of the chart template to be loaded.
    /// :param company: the company we try to load the chart template on.
    ///     If not provided, it is retrieved from the context.
    /// :param install_demo: whether or not we should load demo data right
    ///     after loading the chart template.
    /// :param force_create: Determines the loading behavior. If True, forces
    ///     the creation of new entries; if False, prevents new creations and
    ///     performs updates on existing data where applicable.
    pub async fn try_loading(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut template_code: Value = p.get("template_code", Value::Null)?;
        let company_value: Value = p.get("company", Value::Null)?;
        let install_demo: bool = p.get("install_demo", false)?;
        let force_create: bool = p.get("force_create", true)?;
        p.done()?;
        // `if not company: return`
        if !company_value.is_truthy() {
            return Ok(Ret::None);
        }
        // `if isinstance(company, int): company = self.env['res.company'].browse([company])`
        let company = recs_of_value(&company_value, recs, "res.company");
        // `if not self.env.registry.loaded and not install_demo and not
        //  hasattr(self.env.registry, '_auto_install_template'): warning` — the
        // `_auto_install_template` registry attribute has no slot in the port's
        // registry (it is only set by the module loading flow), so the warning
        // fires like when the attribute is absent — see the status file
        if !recs.env().registry().loaded && !install_demo {
            super::logger().warning(format!(
                "Incorrect usage of try_loading without a fully loaded registry. This could lead \
                 to issues. ({}-{})",
                field_or_false(&company, "name").await?,
                template_code,
            ));
        }

        // `template_code = template_code or company and self._guess_chart_template(company.country_id)`
        if !template_code.is_truthy() {
            let country_id = field_or_false(&company, "country_id").await?;
            template_code = call_value(recs, "_guess_chart_template", &[country_id], &Object::new()).await?;
        }

        // `if template_code in {'syscohada', 'syscebnl'} and template_code != company.chart_template:`
        let chart_template = field_or_false(&company, "chart_template").await?;
        let template_code_str = template_code.as_str().unwrap_or_default();
        if (template_code_str == "syscohada" || template_code_str == "syscebnl")
            && !template_code.py_eq(&chart_template)
        {
            return Err(OdooError::user(format!(
                "The {template_code_str} chart template shouldn't be selected directly. Instead, \
                 you should directly select the chart template related to your country."
            )));
        }

        recs
            .call(
                "_load",
                &[template_code, rec_ids_value(&company)?, v!(install_demo), v!(force_create)],
                &Object::new(),
            )
            .await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_load` (chart_template.py:207).
// ---------------------------------------------------------------------------

method! {
    /// `_load(self, template_code, company, install_demo, force_create=True)`
    /// (chart_template.py:207).
    ///
    /// Install this chart of accounts for the current company.
    ///
    /// :param template_code: code of the chart template to be loaded.
    /// :param company: the company we try to load the chart template on.
    ///     If not provided, it is retrieved from the context.
    /// :param install_demo: whether or not we should load demo data right
    ///     after loading the chart template.
    pub async fn _load(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code_value: Value = p.get("template_code", Value::Null)?;
        let company_value: Value = p.get("company", Value::Null)?;
        let install_demo: bool = p.get("install_demo", false)?;
        let force_create: bool = p.get("force_create", true)?;
        p.done()?;
        let template_code = template_code_value.as_str().unwrap_or_default().to_string();

        // Ensure that the context is the correct one, even if not called by
        // try_loading
        if !recs.env().is_system().await? {
            return Err(OdooError::access("Only administrators can install chart templates"));
        }
        // `self = self.sudo()`
        let recs = recs.sudo(true);
        let company = recs_of_value(&company_value, &recs, "res.company");
        let mapping = ret_object(
            recs.call("_get_chart_template_mapping", &[], &Object::new()).await?,
            "_get_chart_template_mapping",
        )?;
        // `chart_template_mapping[template_code]` — the KeyError of the Python
        // source for an unknown template code
        let chart_template_mapping = mapping
            .get(&template_code)
            .and_then(Value::as_object)
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("KeyError: {template_code:?}")))?;
        if !field_or_false(&company, "country_id").await?.is_truthy() {
            // `company.country_id = chart_template_mapping.get('country_id')`
            let country_id = chart_template_mapping.get("country_id").cloned().unwrap_or(Value::Null);
            company.set("country_id", country_id).await?;
            // Writing the country calls `install_l10n_modules`, which builds a
            // new registry when it installs modules. The Python source rebinds
            // `self` from `self.env()['account.chart.template']` to pick the
            // new registry; the port keeps the current registry (see the
            // status file).
        }
        _load_after_mapping(&recs, &template_code, &chart_template_mapping, &company, install_demo, force_create).await
    }
}

/// The body of `_load` after the chart template mapping is resolved
/// (chart_template.py:226-286).
async fn _load_after_mapping(
    recs: &Records,
    template_code: &str,
    chart_template_mapping: &Object,
    company: &Records,
    mut install_demo: bool,
    force_create: bool,
) -> OdooResult<Ret> {
    let company_id = company.int_ids()?.first().copied().unwrap_or_default();

    // `module_name = chart_template_mapping.get('module');
    //  module = self.env['ir.module.module'].search(...); if module:
    //  module.button_immediate_install(); self = self.env()['account.chart.template']`
    let module_name = chart_template_mapping.get("module").cloned().unwrap_or(Value::Null);
    let module = recs
        .env()
        .model("ir.module.module")
        .search(
            &v!([v!(["name", "=", module_name]), v!(["state", "=", "uninstalled"])]),
            0,
            None,
            None,
        )
        .await?;
    if !module.is_empty() {
        todo!("TODO(port): account/models/chart_template.py:230 uses ir.module.module.button_immediate_install and a fresh registry (units base-ir-module / modules-loading)");
    }

    // To be able to use code translation we load everything in 'en_US'
    // The demo data is still loaded "normally" since code translations cannot
    // be used for them reliably.
    // (Since we rely on the "@template functions" to determine the module to
    // take the code translations from.)
    let original_context_lang = recs.env().context().get("lang").cloned();
    let recs = recs.with_context(vals! {
        "default_company_id": company_id,
        "allowed_company_ids": v!([company_id]),
        "tracking_disable": true,
        "lang": "en_US",
        "chart_template_load": true,
    });
    // `company = self.env['res.company'].browse(company.id)` — also update
    // company.pool
    let company = recs.env().model("res.company").browse(vec![Id::Db(company_id)]);

    let reload_template =
        Value::from(template_code).py_eq(&field_or_false(&company, "chart_template").await?);
    // `company.chart_template = template_code`
    company.set("chart_template", v!(template_code)).await?;

    if !reload_template
        && (!into_value(
            company
                .recs("root_id")
                .await?
                .call("_existing_accounting", &[], &Object::new())
                .await?,
        )
        .is_truthy()
            || install_demo)
    {
        // `children_companies = self.env['res.company'].search([('id', 'child_of', company.id)])`
        let children_companies = recs
            .env()
            .model("res.company")
            .search(&v!([v!(["id", "child_of", company_id])]), 0, None, None)
            .await?;
        // `for model in ('account.move',) + self._get_template_models()[::-1]:`
        let mut models: Vec<&str> = vec!["account.move"];
        models.extend(TEMPLATE_MODELS.iter().rev().copied());
        for model in models {
            if !company.recs("parent_id").await?.is_empty() {
                continue;
            }
            let children_companies = children_companies.clone();
            // `company_field = 'company_id' if 'company_id' in self.env[model] else 'company_ids'`
            let company_field =
                if recs.env().try_model(model)?.class().fields.contains_key("company_id") {
                    "company_id"
                } else {
                    "company_ids"
                };
            let mut records = recs
                .env()
                .model(model)
                .sudo(true)
                .with_context(vals! {"active_test": false})
                .search(&v!([v!([company_field, "child_of", company_id])]), 0, None, None)
                .await?;
            if company_field == "company_ids" {
                // `records_to_keep = records.filtered(lambda r: r.company_ids - children_companies)`
                let records_to_keep = records
                    .filtered(|record| {
                        let children_companies = children_companies.clone();
                        Box::pin(async move {
                            let company_ids = record.recs("company_ids").await?;
                            let kept = company_ids.difference(&children_companies)?;
                            Ok(!kept.is_empty())
                        })
                    })
                    .await?;
                // `records -= records_to_keep`
                records = records.difference(&records_to_keep)?;
                // `for records_for_companies in records_to_keep.grouped('company_ids').values():
                //  records_for_companies.company_ids -= children_companies`
                let grouped = records_to_keep.grouped_field("company_ids").await?;
                for (_, records_for_companies) in grouped.values() {
                    let company_ids = records_for_companies.recs("company_ids").await?;
                    let removed = company_ids.difference(&children_companies)?;
                    // `record.company_ids -= children_companies` — the write of
                    // the difference recordset
                    let unlink_commands: Vec<Value> = removed
                        .ids()
                        .iter()
                        .filter_map(|id| id.as_i64().map(|id| v!([3, id, 0]))) // Command.unlink
                        .collect();
                    if !unlink_commands.is_empty() {
                        records_for_companies
                            .set("company_ids", Value::from_vec(unlink_commands))
                            .await?;
                    }
                }
            }
            // `records.with_context(force_delete=True).unlink()`
            records.with_context(vals! {"force_delete": true}).unlink().await?;
        }
    }

    let mut data = ret_object(
        recs.call("_get_chart_template_data", &[v!(template_code)], &Object::new()).await?,
        "_get_chart_template_data",
    )?;
    // `template_data = data.pop('template_data')` — the KeyError of the
    // Python source when the template carried no template_data section
    let template_data = data
        .shift_remove("template_data")
        .and_then(|value| value.as_object().cloned())
        .ok_or_else(|| OdooError::internal("KeyError: 'template_data'"))?;
    if !company.recs("parent_id").await?.is_empty() {
        // `data = {'res.company': data['res.company']}`
        let company_data = data
            .get("res.company")
            .and_then(|value| value.as_object().cloned())
            .ok_or_else(|| OdooError::internal("KeyError: 'res.company'"))?;
        let mut branch_data = Object::new();
        branch_data.insert("res.company".into(), Value::Object(company_data));
        data = branch_data;
    }

    if reload_template {
        let company_ids = rec_ids_value(&company)?;
        data = into_value(
            recs
                .call(
                    "_pre_reload_data",
                    &[
                        company_ids,
                        Value::Object(template_data.clone()),
                        Value::Object(data.clone()),
                    ],
                    &vals! {"force_create": v!(force_create)},
                )
                .await?,
        )
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal("_pre_reload_data did not return the data"))?;
        install_demo = false;
    }
    // `data = self._pre_load_data(template_code, company, template_data, data)`
    let company_ids = rec_ids_value(&company)?;
    data = ret_object(
        recs
            .call(
                "_pre_load_data",
                &[
                    v!(template_code),
                    company_ids,
                    Value::Object(template_data.clone()),
                    Value::Object(data),
                ],
                &Object::new(),
            )
            .await?,
        "_pre_load_data",
    )?;
    recs.call("_load_data", &[Value::Object(data)], &Object::new()).await?;
    let company_ids = rec_ids_value(&company)?;
    recs
        .call(
            "_post_load_data",
            &[v!(template_code), company_ids, Value::Object(template_data)],
            &Object::new(),
        )
        .await?;
    // `self._load_translations(companies=company)` — the method of unit
    // account-mdl-chart_template_3, reached by name like every model call
    recs
        .call(
            "_load_translations",
            &[],
            &vals! {"companies": rec_ids_value(&company)?},
        )
        .await?;
    // `self.env.cr.cache.pop('account_product_accounts', None)`
    recs.env().cr().cache.lock().expect("cursor cache").remove("account_product_accounts");

    // Install the demo data when the first localization is instanciated on
    // the company
    if install_demo && !reload_template {
        // `try: with self.env.cr.savepoint(): ... except Exception: log`
        let result = recs.env().cr().in_savepoint(|_cr| {
            let recs = recs.clone();
            let company = company.clone();
            let original_context_lang = original_context_lang.clone();
            async move {
                // `self = self.with_context(lang=original_context_lang)`
                let mut lang_context = Object::new();
                if let Some(lang) = &original_context_lang {
                    lang_context.insert("lang".into(), lang.clone());
                }
                let demo_recs = recs.with_context(lang_context);
                demo_recs.call("_install_demo", &[rec_ids_value(&company)?], &Object::new()).await?;
                Ok(Ret::None)
            }
        })
        .await;
        if result.is_err() {
            // Do not rollback installation of CoA if demo data failed
            super::logger().error("Error while loading accounting demo data");
        }
    }
    // `for subsidiary in company.child_ids: self._load(template_code, subsidiary, install_demo, force_create)`
    let child_ids = company.recs("child_ids").await?;
    for subsidiary in child_ids.iter() {
        recs
            .call(
                "_load",
                &[v!(template_code), rec_ids_value(&subsidiary)?, v!(install_demo), v!(force_create)],
                &Object::new(),
            )
            .await?;
    }
    Ok(Ret::None)
}

// ---------------------------------------------------------------------------
// `_install_demo` (chart_template.py:288).
// ---------------------------------------------------------------------------

method! {
    /// `_install_demo(self, companies)` (chart_template.py:288), `@api.model`.
    pub async fn _install_demo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies_value: Value = p.get("companies", Value::Null)?;
        p.done()?;
        // `if not isinstance(companies, models.BaseModel): companies =
        //  self.env['res.company'].browse(companies)` — the recordsets travel
        // as ids through the dynamic calls, so the value is always browsed
        let companies = recs.env().model("res.company").browse(ids_of_value(&companies_value));
        for company in companies.iter() {
            let company_id = company.int_ids()?.first().copied().unwrap_or_default();
            // `self_ctx = self.with_context(default_company_id=company.id,
            //  allowed_company_ids=[company.id], install_mode=True).sudo()`
            let self_ctx = recs
                .with_context(vals! {
                    "default_company_id": company_id,
                    "allowed_company_ids": v!([company_id]),
                    "install_mode": true,
                })
                .sudo(true);
            // `demo_data = self_ctx._get_chart_template_data(company.chart_template, demo=True)`
            let chart_template = field_or_false(&company, "chart_template").await?;
            let demo_data = ret_object(
                self_ctx
                    .call(
                        "_get_chart_template_data",
                        &[chart_template.clone()],
                        &vals! {"demo": v!(true)},
                    )
                    .await?,
                "_get_chart_template_data",
            )?;
            // `self_ctx.with_context(skip_pdf_attachment_generation=True)._load_data(demo_data)`
            self_ctx
                .with_context(vals! {"skip_pdf_attachment_generation": true})
                .call("_load_data", &[Value::Object(demo_data)], &Object::new())
                .await?;
            // `self_ctx._post_load_demo_data(company.chart_template)`
            self_ctx.call("_post_load_demo_data", &[chart_template], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_load_pre_defined_data` (chart_template.py:1405).
// ---------------------------------------------------------------------------

method! {
    /// `_load_pre_defined_data(self, spec)` (chart_template.py:1405): reload
    /// the given fields of the template data on every company (used by the
    /// reporting engines to keep their configuration up to date).
    pub async fn _load_pre_defined_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let spec_value: Value = p.get("spec", Value::Null)?;
        p.done()?;
        let spec = spec_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("spec must be a dict {model: [fnames]}"))?;
        let available_template_codes = ret_object(
            recs.call("_get_chart_template_mapping", &[], &Object::new()).await?,
            "_get_chart_template_mapping",
        )?;
        let codes: Vec<Value> = available_template_codes.keys().map(|code| v!(code.as_str())).collect();
        let companies = recs
            .env()
            .model("res.company")
            .search(
                &v!([v!(["chart_template", "in", Value::from_vec(codes)])]),
                0,
                None,
                Some("parent_path"),
            )
            .await?;
        for company in companies.iter() {
            // `ChartTemplate = self.with_company(company)`
            let chart_template_recs = recs.with_company(&company).await?;
            let chart_template_code = field_or_false(&company, "chart_template").await?;
            let mut pre_defined_data = Object::new();
            for (model, fnames) in &spec {
                // `ChartTemplate._get_chart_template_model_data(company.chart_template, model)`
                let model_data = ret_object(
                    chart_template_recs
                        .call(
                            "_get_chart_template_model_data",
                            &[chart_template_code.clone(), v!(model.as_str())],
                            &Object::new(),
                        )
                        .await?,
                    "_get_chart_template_model_data",
                )?;
                let mut filtered_records = Object::new();
                for (xmlid, values) in &model_data {
                    // `if (filtered_vals := {fname: value for ... if fname in fnames})`
                    let values = values.as_object().cloned().unwrap_or_default();
                    if let Some(filtered) = filtered_vals(&values, fnames) {
                        filtered_records.insert(xmlid.clone(), Value::Object(filtered));
                    }
                }
                pre_defined_data.insert(model.clone(), Value::Object(filtered_records));
            }
            let company_ids = rec_ids_value(&company)?;
            // `ChartTemplate._pre_reload_data(company, {}, pre_defined_data, force_update=True)`
            // — the Python method mutates the data in place; the port threads
            // the returned value (see the status file)
            let mut pre_defined_data_value = Value::Object(pre_defined_data);
            pre_defined_data_value = call_value(
                &chart_template_recs,
                "_pre_reload_data",
                &[company_ids.clone(), Value::object(), pre_defined_data_value.clone()],
                &vals! {"force_update": v!(true)},
            )
            .await?;
            // `ChartTemplate._pre_load_data(company.chart_template, company, {}, pre_defined_data)`
            pre_defined_data_value = call_value(
                &chart_template_recs,
                "_pre_load_data",
                &[
                    chart_template_code.clone(),
                    company_ids,
                    Value::object(),
                    pre_defined_data_value.clone(),
                ],
                &Object::new(),
            )
            .await?;
            // `ChartTemplate._load_data(pre_defined_data)`
            chart_template_recs
                .call("_load_data", &[pre_defined_data_value], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}
