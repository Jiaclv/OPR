//! Port of `odoo/addons/account/models/ir_module.py` (unit
//! account-mdl-decimal_precision): the `IrModuleModule` extension carrying the
//! chart templates of every localization module, and installing the first one
//! on the current company when a module gets installed.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;
use odoo_tools::business_data::get_flag;

// ---------------------------------------------------------------------------
// Module level: `templ()` and `TEMPLATE_REGISTER`
// ---------------------------------------------------------------------------

/// `templ(env, code2country, name=None, country_code='', **kwargs)`
/// (ir_module.py:9): the display dict of one chart template. The Python
/// helper is sync; the port reads the country fields with the async recordset
/// API (the callers are async anyway).
pub(crate) async fn templ(
    code2country: &HashMap<String, Records>,
    name: &Value,
    country_code: &str,
    kwargs: Object,
) -> Value {
    // `country = country_code and code2country.get(country_code.upper())`
    let country = if country_code.is_empty() { None } else { code2country.get(&country_code.to_uppercase()) };
    // `country_name = f"{get_flag(country.code)} {country.name}" if country else ''`
    let country_name = match country {
        Some(country) => {
            // a failed read degrades like a falsy `country_name`
            match country.get("code").await {
                Ok(code) => match country.get("name").await {
                    Ok(name) => format!("{} {}", get_flag(&code.to_string()), name.to_string()),
                    Err(_) => String::new(),
                },
                Err(_) => String::new(),
            }
        }
        None => String::new(),
    };
    // `'name': country_name and (f"{country_name} - {name}" if name else country_name) or name`
    let display_name = if country_name.is_empty() {
        name.clone()
    } else if name.is_truthy() {
        Value::from(format!("{country_name} - {}", name.to_string()))
    } else {
        Value::from(country_name)
    };
    let mut result = Object::new();
    result.insert("name".to_string(), display_name);
    // `'country_id': country and country.id`
    result.insert(
        "country_id".to_string(),
        match country.and_then(|country| country.ids().first().and_then(|id| id.as_i64())) {
            Some(id) => v!(id),
            None => Value::Bool(false),
        },
    );
    // `**kwargs`
    for (key, value) in kwargs {
        result.insert(key, value);
    }
    Value::Object(result)
}

/// `TEMPLATE_REGISTER = {}` (ir_module.py:22): the process-wide cache of the
/// template dicts by module name. Python caches a `frozendict` sorted by
/// sequence; the port caches the same rendering as a `Value` (the `Object`
/// carries the order; the plain `HashMap` only needs lookups by name).
static TEMPLATE_REGISTER: LazyLock<Mutex<HashMap<String, Value>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

// ---------------------------------------------------------------------------
// `class IrModuleModule(models.Model)` (ir_module.py:25)
// ---------------------------------------------------------------------------

/// `class IrModuleModule(models.Model)` (ir_module.py:25): `_inherit = "ir.module.module"`.
pub struct IrModuleModule;

impl ModelDef for IrModuleModule {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.module.module"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // account_templates = fields.Json(compute='_compute_account_templates',
            //                                 exportable=False)
            FieldDef::json("account_templates")
                .compute("_compute_account_templates")
                .exportable(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('state')
            Method::new("_compute_account_templates", compute_account_templates).depends(&["state"]),
            Method::new("_get_module_template", get_module_template),
            Method::new("write", write),
            Method::new("_load_module_terms", load_module_terms),
            Method::new("_register_hook", register_hook),
            Method::new("module_uninstall", module_uninstall),
        ]
    }
}

/// The `Value` of a call that must carry one (`Ret::None` reads as the falsy
/// `False`).
fn call_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

odoo_orm::method! {
    /// `_compute_account_templates(self)` (ir_module.py:31),
    /// `@api.depends('state')`: the chart templates of the module, keyed by
    /// their template code.
    pub async fn compute_account_templates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `code2country = self.env['res.country'].search([]).grouped('code')`
        let countries = recs.search(&v!([]), 0, None, None).await?;
        let grouped = countries.grouped_field("code").await?;
        let mut code2country: HashMap<String, Records> = HashMap::new();
        for (json_key, (_code, country)) in grouped {
            // the JSON key of a string value is the code itself
            code2country.insert(json_key, country);
        }

        for module in recs.iter() {
            // `module._get_module_template()` — a dict `{code: vals}`
            let templates = call_value(
                module.call("_get_module_template", &[], &Object::new()).await?,
                "_get_module_template",
            )?;
            let mut rendered = Object::new();
            if let Some(templates) = templates.as_object() {
                for (code, vals) in templates {
                    // the vals of `_get_module_template` carry their
                    // `country_code` and `name` next to the extra keys the
                    // Python `**kwargs` spreads
                    let name = vals.get("name").cloned().unwrap_or(Value::Bool(false));
                    let country_code =
                        vals.get("country_code").and_then(Value::as_str).unwrap_or_default().to_string();
                    let mut kwargs = vals.as_object().cloned().unwrap_or_default();
                    kwargs.shift_remove("name");
                    kwargs.shift_remove("country_code");
                    let rendered_entry = templ(&code2country, &name, &country_code, kwargs).await;
                    rendered.insert(code.clone(), rendered_entry);
                }
            }
            // `module.account_templates = {...}`
            module.set("account_templates", Value::Object(rendered)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_module_template(self)` (ir_module.py:39): the chart templates
    /// declared by the module, cached per module name.
    pub async fn get_module_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `if self.name not in TEMPLATE_REGISTER:`
        let name = recs.get("name").await?.to_string();
        if let Ok(register) = TEMPLATE_REGISTER.lock() {
            if let Some(cached) = register.get(&name) {
                return Ok(Ret::Value(cached.clone()));
            }
        }
        // `chart_category = self.env.ref('base.module_category_accounting_localizations_account_charts')`
        let chart_category = recs
            .env()
            .ref_("base.module_category_accounting_localizations_account_charts", true)
            .await?
            .ok_or_else(|| OdooError::internal("No record found for unique ID base.module_category_accounting_localizations_account_charts"))?;
        // `if (self.category_id == chart_category or self.name == 'account')
        //     and (modules.Manifest.for_addon(self.name) or {}).get('installable'):`
        let category_id = recs.recs("category_id").await?;
        let category_matches = !category_id.is_empty() && category_id == chart_category;
        let installable = odoo_modules::module::manifest_for_addon(&name, false)?
            .map(|addon| addon.manifest.installable)
            .unwrap_or(false);
        let mut templates: Vec<(String, Object)> = Vec::new();
        if (category_matches || name == "account") && installable {
            // The Python body walks `odoo.addons.<name>.models` with
            // `getmembers` and collects the functions carrying the
            // `_l10n_template` marker with `model == 'template_data'`; the
            // port reads them from the process-wide template register (the
            // `TemplateFunc` table of unit account-mdl-chart_template_2).
            for func in crate::models::chart_template_2::template_register::template_register() {
                // `template_function`: the marker's model is 'template_data',
                // and the function originates from this module
                // (`fct._module`, ir_module.py:55-56).
                if func.model != "template_data" || func.module != name {
                    continue;
                }
                // `if (template_values := fct(self.env['account.chart.template'])) is not None:`
                let chart_template = recs.model("account.chart.template");
                let code = func.template.unwrap_or("");
                let Some(template_values) = func.call(&chart_template, code).await? else {
                    continue;
                };
                // `country = template_values.get('country', '')`
                let country = template_values.get("country").cloned().unwrap_or(Value::Bool(false));
                // `country_code = country or code.split('_')[0] if country is not None else None`
                let country_code = if country.is_null() {
                    Value::Null
                } else {
                    match country.as_str().filter(|country| !country.is_empty()) {
                        Some(country) => Value::from(country.to_string()),
                        None => Value::from(code.split('_').next().unwrap_or("").to_string()),
                    }
                };
                let mut entry = Object::new();
                entry.insert("name".to_string(), template_values.get("name").cloned().unwrap_or(Value::Bool(false)));
                entry.insert("parent".to_string(), template_values.get("parent").cloned().unwrap_or(Value::Bool(false)));
                entry.insert(
                    "sequence".to_string(),
                    template_values.get("sequence").cloned().unwrap_or(v!(1)),
                );
                entry.insert("country".to_string(), country);
                entry.insert("country_code".to_string(), country_code);
                entry.insert(
                    "visible".to_string(),
                    template_values.get("visible").cloned().unwrap_or(Value::Bool(true)),
                );
                entry.insert("module".to_string(), Value::from(name.as_str()));
                templates.push((code.to_string(), entry));
            }
        }
        // `TEMPLATE_REGISTER[self.name] = frozendict(sorted(templates.items(),
        // key=lambda kv: kv[1]['sequence']))` — the port sorts by the sequence
        // value and keeps the order in the `Object`.
        templates.sort_by_key(|(_code, entry)| entry.get("sequence").and_then(Value::as_i64).unwrap_or(1));
        let mut sorted = Object::new();
        for (code, entry) in templates {
            sorted.insert(code, Value::Object(entry));
        }
        let sorted = Value::Object(sorted);
        if let Ok(mut register) = TEMPLATE_REGISTER.lock() {
            register.insert(name, sorted.clone());
        }
        Ok(Ret::Value(sorted))
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (ir_module.py:72): instantiate the first template
    /// of the module on the current company upon installing the module.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals: Object = p
            .get::<Value>("vals", Value::Null)?
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("write() expects a dict of values"))?;
        p.done()?;

        // `was_installed = len(self) == 1 and self.state in ('installed', 'to upgrade', 'to remove')`
        let was_installed = recs.len() == 1
            && matches!(
                recs.get("state").await?.to_string().as_str(),
                "installed" | "to upgrade" | "to remove"
            );
        // `res = super().write(vals)`
        let res = cx.call_super(recs, args, kwargs).await?;
        // `is_installed = len(self) == 1 and self.state == 'installed'`
        let is_installed = recs.len() == 1 && recs.get("state").await?.to_string() == "installed";
        if !was_installed && is_installed {
            let module_name = recs.get("name").await?.to_string();
            // `if self.name != 'account':`
            if module_name != "account" {
                // `for demo in [False, True] if self.demo else [False]:`
                let demo_values: Vec<bool> = if recs.get("demo").await?.is_truthy() { vec![false, true] } else { vec![false] };
                for demo in demo_values {
                    // `for company in self.env['res.company'].search(
                    //     [('chart_template', '!=', False)], order="parent_path"):`
                    let companies = recs
                        .model("res.company")
                        .search(&v!([v!(["chart_template", "!=", false])]), 0, None, Some("parent_path"))
                        .await?;
                    for company in companies.iter() {
                        // `ChartTemplate = self.env['account.chart.template'].with_company(company)`
                        let chart_template = recs.model("account.chart.template").with_company(&company).await?;
                        // `module_template_data = ChartTemplate._get_chart_template_data(
                        //     company.chart_template, demo, self.name)`
                        let chart = company.get("chart_template").await?;
                        let module_template_data = call_value(
                            chart_template
                                .call(
                                    "_get_chart_template_data",
                                    &[chart.clone(), Value::from(demo), v!(module_name.as_str())],
                                    &Object::new(),
                                )
                                .await?,
                            "account.chart.template._get_chart_template_data",
                        )?;
                        let mut module_template_data = match module_template_data {
                            Value::Object(data) => data,
                            _ => Object::new(),
                        };
                        // `module_template_data.pop('template_data', None)`
                        module_template_data.shift_remove("template_data");
                        // `if module_template_data:`
                        if !module_template_data.is_empty() {
                            let data = Value::Object(module_template_data.clone());
                            // `ChartTemplate._pre_reload_data(company, {}, module_template_data, force_update=True)`
                            chart_template
                                .call(
                                    "_pre_reload_data",
                                    &[rec_ids_value_or_false(&company)?, v!({}), data.clone()],
                                    &vals! {"force_update": true},
                                )
                                .await?;
                            // `ChartTemplate._pre_load_data(company.chart_template, company, {}, module_template_data)`
                            chart_template
                                .call(
                                    "_pre_load_data",
                                    &[chart.clone(), rec_ids_value_or_false(&company)?, v!({}), data.clone()],
                                    &Object::new(),
                                )
                                .await?;
                            // `ChartTemplate._load_data(module_template_data)`
                            chart_template.call("_load_data", &[data], &Object::new()).await?;
                        }
                    }
                }
            }

            // `if (not self.env.company.chart_template and self.account_templates
            //     and (guessed := next((tname for tname, tvals in self.account_templates.items()
            //         if (self.env.company.country_id.id and tvals['country_id'] == self.env.company.country_id.id)
            //         or tname == 'generic_coa'), None))):`
            let company = recs.env().company().await?;
            let chart_template_of_company = company.get("chart_template").await?;
            let account_templates = recs.get("account_templates").await?;
            let mut guessed: Option<String> = None;
            if !chart_template_of_company.is_truthy() && account_templates.is_truthy() {
                let company_country_id = company.recs("country_id").await?.ids().first().and_then(|id| id.as_i64());
                if let Some(templates) = account_templates.as_object() {
                    for (tname, tvals) in templates {
                        let matches_country = company_country_id.is_some()
                            && tvals.get("country_id").and_then(Value::to_i64) == company_country_id;
                        if matches_country || tname == "generic_coa" {
                            guessed = Some(tname.clone());
                            break;
                        }
                    }
                }
            }
            if let Some(_guessed) = guessed {
                // `self.env.registry._auto_install_template = try_loading` —
                // the port's `Registry` has no slot for the deferred
                // `_auto_install_template` hook; the integrator wires it (see
                // the status file)
                todo!(
                    "TODO(port): ir_module.py:98-103 defers the template installation through the registry \
                     attribute `_auto_install_template` (no Registry slot in the port)"
                );
            }
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `_load_module_terms(self, modules, langs, overwrite=False)`
    /// (ir_module.py:106): after the terms of the `account` module load, load
    /// the chart template translations and the tax tags.
    pub async fn load_module_terms(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let modules: Value = p.get("modules", Value::Null)?;
        let langs: Value = p.get("langs", Value::Null)?;
        let overwrite: bool = p.get("overwrite", false)?;
        p.done()?;
        // `super()._load_module_terms(modules, langs, overwrite=overwrite)`
        let mut super_kwargs = Object::new();
        super_kwargs.insert("overwrite".to_string(), Value::from(overwrite));
        cx.call_super(recs, &[modules.clone(), langs.clone()], &super_kwargs).await?;
        // `if 'account' in modules:`
        let in_modules = modules
            .as_slice()
            .map(|items| items.iter().any(|item| item.as_str() == Some("account")))
            .unwrap_or(false);
        if in_modules {
            // `if self.env.registry.loaded:
            //      load_account_translations(self.env)
            //  else:
            //      self.env.registry._delayed_account_translator = load_account_translations`
            if recs.env().registry().loaded {
                // `env['account.chart.template']._load_translations(langs=langs)`
                let mut load_kwargs = Object::new();
                load_kwargs.insert("langs".to_string(), langs.clone());
                recs.model("account.chart.template").call("_load_translations", &[], &load_kwargs).await?;
                // `env['account.account.tag']._translate_tax_tags(langs=langs)`
                recs.model("account.account.tag").call("_translate_tax_tags", &[], &load_kwargs).await?;
            } else {
                todo!(
                    "TODO(port): ir_module.py:114-115 defers the account translations through the registry \
                     attribute `_delayed_account_translator` (no Registry slot in the port)"
                );
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_register_hook(self)` (ir_module.py:117): run the hooks deferred
    /// during the module loading.
    pub async fn register_hook(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `super()._register_hook()`
        cx.call_super(recs, args, kwargs).await?;
        // `if hasattr(self.env.registry, '_delayed_account_translator'): ...` /
        // `if hasattr(self.env.registry, '_auto_install_template'): ...` — the
        // port's `Registry` cannot carry these attributes (the deferred
        // setters above are `todo!()`), so `hasattr` is always False and the
        // consumption disappears with them; the integrator wires the hooks
        // (see the status file)
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `module_uninstall(self)` (ir_module.py:126): clear the chart template
    /// of the companies using a template of the uninstalled modules.
    pub async fn module_uninstall(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `unlinked_templates = [code for template in self.mapped('account_templates')
        //     if template for code in template]`
        let mut unlinked_templates: Vec<Value> = Vec::new();
        for template in recs.mapped("account_templates").await? {
            if template.is_truthy() {
                if let Some(templates) = template.as_object() {
                    unlinked_templates.extend(templates.keys().map(|code| Value::from(code.as_str())));
                }
            }
        }
        if !unlinked_templates.is_empty() {
            // `companies = self.env['res.company'].search([('chart_template', 'in', unlinked_templates)])`
            let companies = recs
                .model("res.company")
                .search(&v!([v!(["chart_template", "in", Value::from_vec(unlinked_templates)])]), 0, None, None)
                .await?;
            // `companies.chart_template = False`
            companies.set("chart_template", v!(false)).await?;
            // `companies.flush_recordset()`
            companies.flush_recordset(None).await?;
        }
        // `return super().module_uninstall()`
        cx.call_super(recs, args, kwargs).await
    }
}

/// The ids of a recordset as a dynamic-call argument; an empty recordset is
/// `False`, like a falsy Python recordset.
fn rec_ids_value_or_false(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(db_id) => ids.push(Value::Int(db_id)),
            None => return Err(OdooError::internal("cannot pass a not-yet-saved recordset through a dynamic call")),
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrModuleModule)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    /// The null-cursor environment with a minimal `res.country` (plus the
    /// `ir.default` stub the field reads consult), and one browsed country
    /// record. The registry has no rows, so the field reads of the record
    /// resolve to falsy values (like Python reading a browsed-but-unknown
    /// record).
    fn fixture() -> (Environment, Records) {
        let mut registry = Registry::init("test_db_ir_module", Vec::new());
        let mut class = ModelClass::new("res.country", ModelMeta::new("res.country"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("code".into(), FieldDef::char("code"));
        class.fields.insert("name".into(), FieldDef::char("name"));
        registry.set_model("res.country", Arc::new(class));
        // the reads of a browsed record go through the ir.default lookup
        registry.set_model("ir.default", Arc::new(ModelClass::new("ir.default", ModelMeta::new("ir.default"))));
        let env = Environment::null_cursor(Arc::new(registry));
        let country = env.model("res.country").browse(vec![Id::Db(1)]);
        (env, country)
    }

    #[test]
    fn test_meta_fields_and_methods_match_the_python_extension() {
        let def = IrModuleModule;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.module.module".to_string()]);
        // account_templates = fields.Json(compute=..., exportable=False)
        let fields = def.fields();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "account_templates");
        assert_eq!(fields[0].ty, odoo_orm::fields::FieldType::Json);
        assert_eq!(fields[0].exportable, Some(false));
        assert_eq!(
            fields[0].compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name),
            Some("_compute_account_templates")
        );

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_account_templates",
                "_get_module_template",
                "write",
                "_load_module_terms",
                "_register_hook",
                "module_uninstall",
            ]
        );
        // @api.depends('state')
        let depends = methods
            .iter()
            .find(|m| m.name == "_compute_account_templates")
            .map(|m| m.flags.depends.clone())
            .unwrap_or_default();
        assert_eq!(depends, vec!["state"]);
    }

    #[tokio::test]
    async fn test_templ_builds_the_python_dict() {
        let (_env, country) = fixture();
        let mut code2country: HashMap<String, Records> = HashMap::new();
        code2country.insert("BE".to_string(), country);

        // with a country entry whose fields cannot resolve without a
        // database (the null cursor has no rows: the reads error out and the
        // country name degrades to `''`), `templ` still carries the country
        // id through and renders the plain name
        let kwargs = vals! {"parent": "l10n_be", "sequence": 1, "visible": true, "module": "l10n_be"};
        let result = templ(&code2country, &v!("Belgium - PCMN"), "be", kwargs).await;
        let result = result.as_object().unwrap();
        assert_eq!(result.get("country_id"), Some(&v!(1)));
        // `country_name and (...) or name` — no resolvable country name here
        assert_eq!(result.get("name"), Some(&v!("Belgium - PCMN")));
        // the kwargs spread through, `country_code` is consumed
        assert_eq!(result.get("parent"), Some(&v!("l10n_be")));
        assert_eq!(result.get("sequence"), Some(&v!(1)));
        assert_eq!(result.get("visible"), Some(&v!(true)));
        assert_eq!(result.get("module"), Some(&v!("l10n_be")));
        assert!(!result.contains_key("country_code"));

        // an unknown country code gives `country = None`: the plain name
        let kwargs = vals! {"parent": "generic"};
        let result = templ(&code2country, &v!("Generic COA"), "zz", kwargs).await;
        let result = result.as_object().unwrap();
        assert_eq!(result.get("name"), Some(&v!("Generic COA")));
        assert_eq!(result.get("country_id"), Some(&Value::Bool(false)));

        // an empty country code too
        let kwargs = vals! {"visible": true};
        let result = templ(&code2country, &v!("X"), "", kwargs).await;
        assert_eq!(result.as_object().unwrap().get("name"), Some(&v!("X")));
    }

    #[tokio::test]
    async fn test_get_flag_prefixes_the_country_name() {
        // `f"{get_flag(country.code)} {country.name}"` — the flag of BE is the
        // regional-indicator pair
        assert_eq!(get_flag("BE"), "\u{1f1e7}\u{1f1ea}");
        // a falsy country code gives no flag (the `country_name and ...` truthiness)
        assert_eq!(get_flag("False"), "");
        assert_eq!(get_flag(""), "");
    }
}
