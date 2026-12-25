//! Port of `odoo/addons/account/models/chart_template.py` lines 1555-1614
//! (unit account-mdl-chart_template_3): the tail of the `AccountChartTemplate`
//! class (`account.chart.template`, a `models.AbstractModel` defined at line
//! 91) — the `_load_translations` method, the last one of the class.
//!
//! The range declares no field, so this file is a pure `_inherit =
//! 'account.chart.template'` extension (`ModelMeta::extending`): only the
//! methods whose `def` lies in lines 1555-1614 are registered here. The
//! defining part of the class (L91-1553) is ported by unit
//! account-mdl-chart_template_2 (`chart_template_2.rs`). The unit crates do
//! not see each other: `_load_translations` calls `_get_chart_template_mapping`
//! (L126, unit account-mdl-chart_template_2) dynamically, as RPC does.

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use regex::Regex;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use crate::models::account_move_4::{ids_of_value, rec_ids_value_of, ret_value};

/// `re.match(r"<div>.*</div>", value)` (chart_template.py:1605): the value is
/// a whole `<div>..</div>` block (anchored at the start like Python `re.match`).
static DIV_WRAPPED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<div>.*</div>").expect("a valid regex"));

/// The methods of `AccountChartTemplate` whose `def` lies in lines 1555-1614
/// of `chart_template.py`, registered as a pure `_inherit =
/// 'account.chart.template'` extension.
pub struct AccountChartTemplatePart3;

impl ModelDef for AccountChartTemplatePart3 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["account.chart.template"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the range declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // `_load_translations(self, langs=None, companies=None,
            // template_data=None)` (chart_template.py:1555): no decorator in
            // the Python source
            Method::new("_load_translations", _load_translations),
        ]
    }
}

method! {
    /// `_load_translations(self, langs=None, companies=None, template_data=None)`
    /// (chart_template.py:1555-1614): load the translations of the chart
    /// template.
    ///
    /// * `langs`: the lang codes to load the translations for. If one of the
    ///   codes is not present, we are looking for its more generic locale
    ///   (i.e. `en` instead of `en_US`).
    /// * `companies`: the companies to load the translations for.
    ///
    /// The gathering runs through `tools/translate.py`'s `TranslationImporter`,
    /// ported in the `odoo-modules` crate (`translate_io`).
    pub async fn _load_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let langs_arg: Option<Vec<String>> = p.opt("langs")?;
        let companies_arg: Option<Value> = p.opt("companies")?;
        let template_data: Option<Value> = p.opt("template_data")?;
        p.done()?;

        // `langs = langs or [code for code, _name in self.env['res.lang'].get_installed()]`
        // (chart_template.py:1564)
        let langs = match &langs_arg {
            Some(langs) if !langs.is_empty() => langs.clone(),
            _ => installed_lang_codes(recs).await?,
        };

        // `available_template_codes = list(self._get_chart_template_mapping(get_all=True))`
        // (chart_template.py:1565) — `_get_chart_template_mapping` is ported by
        // unit account-mdl-chart_template_2; the call is dynamic, as RPC does it.
        let mapping = match recs.call("_get_chart_template_mapping", &[], &vals! {"get_all": true}).await? {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_get_chart_template_mapping did not return a dict")),
        };
        let Some(mapping) = mapping.as_object() else {
            return Err(OdooError::internal("_get_chart_template_mapping did not return a dict"));
        };
        let available_template_codes: Vec<String> = mapping.keys().cloned().collect();

        // `companies = companies or self.env['res.company'].search([('chart_template', 'in', available_template_codes)])`
        // (chart_template.py:1566) — the argument travels as its ids value
        // (contract §14); it is browsed back here.
        let companies = match &companies_arg {
            Some(companies) if companies.is_truthy() => {
                recs.model("res.company").browse(ids_of_value(companies))
            }
            _ => {
                recs.model("res.company")
                    .search(
                        &v!([v!(["chart_template", "in", v!(available_template_codes.clone())])]),
                        0,
                        None,
                        None,
                    )
                    .await?
            }
        };

        // `translation_importer = TranslationImporter(self.env.cr, verbose=False)`
        // (chart_template.py:1568)
        let mut translation_importer =
            odoo_modules::translate_io::importer::TranslationImporter::new(recs.env().cr().clone(), false)?;

        // Gather translations for records that are created from the chart_template data
        for company in companies.iter() {
            // chart_template_data = template_data or self.env['account.chart.template']
            //     .with_context(ignore_missing_tags=True).with_company(company).sudo()
            //     ._get_chart_template_data(company.chart_template)
            let chart_template_data = match &template_data {
                Some(td) if td.is_truthy() => td.clone(),
                _ => {
                    let data_model = recs
                        .model("account.chart.template")
                        .with_context(vals! {"ignore_missing_tags": true})
                        .with_company(&company)
                        .await?
                        .sudo(true);
                    match data_model
                        .call(
                            "_get_chart_template_data",
                            &[company.get("chart_template").await?],
                            &Object::new(),
                        )
                        .await?
                    {
                        Ret::Value(value) => value,
                        _ => {
                            return Err(OdooError::internal(
                                "_get_chart_template_data did not return a dict",
                            ))
                        }
                    }
                }
            };
            // chart_template_data.pop('template_data', None)
            let mut chart_template_data = match chart_template_data {
                Value::Object(object) => object,
                other => {
                    return Err(OdooError::internal(format!(
                        "_get_chart_template_data must return a dict, got {}",
                        other.type_name()
                    )))
                }
            };
            chart_template_data.shift_remove("template_data");
            for (mname, data) in &chart_template_data {
                let data = data.as_object().cloned().ok_or_else(|| {
                    OdooError::internal("_get_chart_template_data sections must be dicts")
                })?;
                for (_xml_id, record) in &data {
                    let record = record.as_object().cloned().ok_or_else(|| {
                        OdooError::internal("a chart template record must be a dict")
                    })?;
                    // fnames = {fname.split('@')[0] for fname in record
                    //           if fname != '__translation_module__'}
                    let mut fnames: Vec<String> = Vec::new();
                    for fname in record.keys() {
                        if fname != "__translation_module__" {
                            let base = fname.split('@').next().unwrap_or(fname).to_string();
                            if !fnames.contains(&base) {
                                fnames.push(base);
                            }
                        }
                    }
                    for lang in &langs {
                        for fname in &fnames {
                            // field = self.env[mname]._fields.get(fname)
                            // if not field or not field.translate: continue
                            let Ok(class) = recs.env().registry().get_model(mname) else {
                                continue;
                            };
                            let Some(field) = class.field(fname) else {
                                continue;
                            };
                            if !field.is_translated() {
                                continue;
                            }
                            // field_translation = self._get_field_translation(record, fname, lang)
                            let field_translation = ret_value(
                                recs
                                    .call(
                                        "_get_field_translation",
                                        &[Value::Object(record.clone()), Value::from(fname.clone()), Value::from(lang.clone())],
                                        &Object::new(),
                                    )
                                    .await?,
                                "_get_field_translation",
                            )?;
                            if field_translation.is_truthy() {
                                // xml_id = _xml_id if '.' in _xml_id else self.company_xmlid(_xml_id, company)
                                let xml_id = if _xml_id.contains('.') {
                                    _xml_id.clone()
                                } else {
                                    ret_value(
                                        recs
                                            .call(
                                                "company_xmlid",
                                                &[Value::from(_xml_id.clone()), rec_ids_value_of(&company)?],
                                                &Object::new(),
                                            )
                                            .await?,
                                        "company_xmlid",
                                    )?
                                    .to_string()
                                };
                                // translation_importer.model_translations[mname][fname][xml_id][lang] =
                                //     field_translation
                                let translation = match &field_translation {
                                    Value::Str(text) => text.clone(),
                                    other => other.to_string(),
                                };
                                translation_importer
                                    .model_translations
                                    .entry(mname.clone())
                                    .or_default()
                                    .entry(fname.clone())
                                    .or_default()
                                    .entry(xml_id)
                                    .or_default()
                                    .insert(lang.clone(), translation);
                            }
                        }
                    }
                }
            }
        }

        // Gather translations for the TEMPLATE_MODELS records that are not created
        // from the chart_template data
        // translation_langs = [lang for lang in langs if lang != 'en_US'] — there
        // are no code translations for 'en_US' (original language)
        let translation_langs: Vec<String> =
            langs.iter().filter(|lang| lang != &"en_US").cloned().collect();
        // for (mname, _xml_id, module, fields) in
        //     self._get_untranslated_translatable_template_model_records(translation_langs, companies)
        let untranslated = ret_value(
            recs
                .call(
                    "_get_untranslated_translatable_template_model_records",
                    &[Value::from_vec(translation_langs.iter().map(Value::from).collect::<Vec<_>>())],
                    &vals! {"companies": rec_ids_value_of(&companies)?},
                )
                .await?,
            "_get_untranslated_translatable_template_model_records",
        )?;
        for row in untranslated.as_slice().unwrap_or(&[]) {
            let Some(items) = row.as_slice() else {
                return Err(OdooError::internal(
                    "_get_untranslated_translatable_template_model_records must return (mname, xml_id, module, fields) rows",
                ));
            };
            let mname = items.first().cloned().unwrap_or(Value::Bool(false)).to_string();
            let xml_id = items.get(1).cloned().unwrap_or(Value::Bool(false)).to_string();
            let module = items.get(2).cloned().unwrap_or(Value::Bool(false)).to_string();
            let fields = items.get(3).cloned().unwrap_or(Value::Bool(false));
            let Some(fields) = fields.as_object() else {
                return Err(OdooError::internal(
                    "_get_untranslated_translatable_template_model_records rows must carry a fields dict",
                ));
            };
            for (field_name, value) in fields {
                // if not value or 'en_US' not in value: continue
                let Some(value_map) = value.as_object() else {
                    continue;
                };
                if value.is_empty() || !value_map.contains_key("en_US") {
                    continue;
                }
                let value_en_us = value_map.get("en_US").cloned().unwrap_or(Value::Bool(false));
                let value_en_us = value_en_us.to_string();
                // xml_id = f"{module}.{_xml_id}"
                let xml_id = format!("{module}.{xml_id}");
                for lang in translation_langs.iter().filter(|lang| !value_map.contains_key(*lang)) {
                    // if lang in translation_importer.model_translations[mname][field][xml_id]: continue
                    let already = translation_importer
                        .model_translations
                        .get(&mname)
                        .and_then(|fields| fields.get(field_name))
                        .and_then(|xmlids| xmlids.get(&xml_id))
                        .is_some_and(|langs| langs.contains_key(lang));
                    if already {
                        continue;
                    }
                    let modules: Vec<&str> = if module != "account" {
                        vec![&module, "account"]
                    } else {
                        vec!["account"]
                    };
                    for code_module in modules {
                        let mut value_translated = crate::models::chart_template::get_python_translation(
                            code_module,
                            lang,
                            &value_en_us,
                        )?;
                        // if not value_translated and re.match(r"<div>.*</div>", value_en_US):
                        //     # Manage HTML fields sanitized when no html tag was provided
                        if value_translated.is_none() && DIV_WRAPPED.is_match(&value_en_us) {
                            // value_en_US[5:-6] — the value without its <div>/</div>
                            let unwrapped = &value_en_us[5..value_en_us.len().saturating_sub(6)];
                            value_translated =
                                crate::models::chart_template::get_python_translation(code_module, lang, unwrapped)?;
                            if let Some(translated) = &value_translated {
                                value_translated = Some(format!("<div>{translated}</div>"));
                            }
                        }
                        if let Some(translated) = &value_translated {
                            // translation_importer.model_translations[mname][field][xml_id][lang] =
                            //     value_translated
                            translation_importer
                                .model_translations
                                .entry(mname.clone())
                                .or_default()
                                .entry(field_name.clone())
                                .or_default()
                                .entry(xml_id.clone())
                                .or_default()
                                .insert(lang.clone(), translated.clone());
                            break;
                        }
                    }
                }
            }
        }

        // translation_importer.save(overwrite=False)
        translation_importer.save(false, false).await?;
        Ok(Ret::None)
    }
}

/// The list comprehension of chart_template.py:1564: the codes of the
/// installed languages — `[code for code, _name in self.env['res.lang']
/// .get_installed()]`. `res.lang.get_installed()` is ported by unit
/// base-res-currency; it returns `[(code, name)]` pairs.
async fn installed_lang_codes(recs: &Records) -> OdooResult<Vec<String>> {
    let installed = match recs.model("res.lang").call("get_installed", &[], &Object::new()).await? {
        Ret::Value(value) => value,
        _ => {
            return Err(OdooError::internal(
                "res.lang.get_installed() did not return a list of (code, name) pairs",
            ))
        }
    };
    let Some(pairs) = installed.as_slice() else {
        return Err(OdooError::internal(
            "res.lang.get_installed() did not return a list of (code, name) pairs",
        ));
    };
    let mut codes = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let Some(code) = pair.idx(0).and_then(Value::as_str) else {
            return Err(OdooError::internal(
                "res.lang.get_installed() did not return a list of (code, name) pairs",
            ));
        };
        codes.push(code.to_string());
    }
    Ok(codes)
}

/// The model classes of this unit file, in the order of the Python file: the
/// range only extends `account.chart.template` (the class itself is defined by
/// unit account-mdl-chart_template_2).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountChartTemplatePart3)]
}

// ---------------------------------------------------------------------------
// Tests: the model description and the control flow of the ported prelude of
// `_load_translations`, on a null cursor (`Cursor::null`: every statement
// succeeds and queries return no rows — these tests exercise control flow,
// not SQL; anything needing a real database is not covered). The importer
// part is the todo!() that ends the method: the tests observe where the call
// stops by the panic message or by the fixture model the default branches
// look up.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;

    use odoo::init::SUPERUSER_ID;
    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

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

    /// The unit's model class, with its methods and the
    /// `_get_chart_template_mapping` fixture (the method itself is ported by
    /// unit account-mdl-chart_template_2) installed over the base methods.
    /// The fixture gives the class the rec_name / display_name machinery the
    /// relational search of chart_template.py:1566 resolves its string values
    /// with (`models.py:514-519`: `display_name` searches through
    /// `_search_display_name`).
    fn chart_template_class() -> ModelClass {
        let mut class = ModelClass::new(
            "account.chart.template",
            AccountChartTemplatePart3.meta().rec_name("name"),
        );
        class.fields.insert("id".to_string(), defined("account.chart.template", FieldDef::id()));
        class.fields.insert(
            "name".to_string(),
            defined("account.chart.template", FieldDef::char("name").store(true)),
        );
        class.fields.insert(
            "display_name".to_string(),
            defined(
                "account.chart.template",
                FieldDef::char("display_name")
                    .string("Display Name")
                    .compute("_compute_display_name")
                    .search("_search_display_name"),
            ),
        );
        let mut overrides = AccountChartTemplatePart3.methods();
        overrides.push(Method::new("_get_chart_template_mapping", stub_get_chart_template_mapping));
        install(class, overrides)
    }

    /// A minimal `res.lang` class with the `get_installed` fixture (the
    /// method itself is ported by unit base-res-currency).
    fn lang_class() -> ModelClass {
        let mut class = ModelClass::new("res.lang", ModelMeta::new("res.lang"));
        class.fields.insert("id".to_string(), defined("res.lang", FieldDef::id()));
        install(class, vec![Method::new("get_installed", stub_get_installed)])
    }

    /// A minimal `res.company` class with the `chart_template` field the
    /// search of chart_template.py:1566 filters on.
    fn company_class() -> ModelClass {
        let mut class = ModelClass::new("res.company", ModelMeta::new("res.company"));
        class.fields.insert("id".to_string(), defined("res.company", FieldDef::id()));
        class.fields.insert(
            "chart_template".to_string(),
            defined(
                "res.company",
                FieldDef::many2one("chart_template", "account.chart.template").store(true),
            ),
        );
        install(class, Vec::new())
    }

    /// A registry with the `account.chart.template` class of this unit,
    /// optionally the models the default branches touch, on a null-cursor
    /// superuser environment.
    fn test_env(with_res_lang: bool, with_res_company: bool) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.chart.template", Arc::new(chart_template_class()));
        if with_res_lang {
            registry.set_model("res.lang", Arc::new(lang_class()));
        }
        if with_res_company {
            registry.set_model("res.company", Arc::new(company_class()));
        }
        Environment::new(
            Cursor::null("test_db"),
            SUPERUSER_ID,
            Object::new(),
            true,
            Arc::new(registry),
        )
        .expect("environment")
    }

    method! {
        /// The fixture `_get_chart_template_mapping` (the method is ported by
        /// unit account-mdl-chart_template_2): a small mapping, like the ones
        /// the Python tests patch in.
        async fn stub_get_chart_template_mapping(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = recs;
            let mut p = Params::new(args, kwargs);
            let get_all: bool = p.get("get_all", false)?;
            p.done()?;
            let _ = get_all;
            Ok(Ret::Value(v!({
                "generic_coa": v!({"name": "Generic", "visible": true}),
                "fr": v!({"name": "France", "visible": true}),
            })))
        }
    }

    method! {
        /// The fixture `res.lang.get_installed()` (the method is ported by
        /// unit base-res-currency): the installed languages as `(code, name)`
        /// pairs.
        async fn stub_get_installed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = recs;
            Params::new(args, kwargs).done()?;
            Ok(Ret::Value(v!([
                v!(["en_US", "English (US)"]),
                v!(["fr_FR", "Français"]),
            ])))
        }
    }

    /// The meta attributes: a pure extension of `account.chart.template`.
    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = AccountChartTemplatePart3;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["account.chart.template".to_string()]);
    }

    /// The range declares no field of its own.
    #[test]
    fn test_no_fields_in_the_range() {
        assert!(AccountChartTemplatePart3.fields().is_empty());
    }

    /// The only method whose `def` lies in lines 1555-1614.
    #[test]
    fn test_methods_are_all_registered_in_python_order() {
        let names: Vec<&str> = AccountChartTemplatePart3.methods().iter().map(|m| m.name).collect();
        assert_eq!(names, ["_load_translations"]);
        // no decorator in the Python source
        let method = &AccountChartTemplatePart3.methods()[0];
        assert!(!method.flags.model);
        assert!(!method.flags.readonly);
    }

    /// Explicit `langs`, `companies` and `template_data`: the gathering loop
    /// consumes the given template data and goes on to the
    /// untranslated-records gathering. Ignored on the null-cursor fixture:
    /// `_load_translations` constructs `TranslationImporter::new(cr)`, whose
    /// `Registry::get_or_new(cr.dbname())` resolves the "test_db" registry
    /// through the live PostgreSQL pool and times out when the database is
    /// not reachable (the passing sibling test only skips the loop because
    /// its `companies` search returns nothing before the same construction —
    /// reachability is order- and environment-dependent). The lead-side fix
    /// is a public `Registry::register` (or a detached-registry constructor
    /// on `TranslationImporter`) so null-cursor fixtures can inject the
    /// fixture registry.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "TranslationImporter::new resolves the fixture dbname through the live PostgreSQL pool (pool timeout on a no-DB machine); needs Registry::register or a detached-registry constructor"]
    async fn test_load_translations_reaches_the_gathering_loop() {
        let env = test_env(true, true);
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let err = recs
            .call(
                "_load_translations",
                &[],
                &vals! {
                    "langs": v!(["en_US"]),
                    "companies": v!([1]),
                    "template_data": v!({"account.account": v!({})}),
                },
            )
            .await
            .expect_err("the untranslated-records gathering runs");
        assert!(
            format!("{err}").contains("_get_untranslated_translatable_template_model_records"),
            "{err}"
        );
    }

    /// `langs=None` (chart_template.py:1564): the default branch looks
    /// `self.env['res.lang']` up — with no `res.lang` in the fixture registry
    /// the lookup itself is the observable.
    #[tokio::test]
    #[should_panic(expected = "\"res.lang\" not found in registry")]
    async fn test_load_translations_defaults_langs_to_the_installed_ones() {
        let env = test_env(false, false);
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        recs.call("_load_translations", &[], &vals! {"companies": v!([1])}).await.expect("call");
    }

    /// The list comprehension of chart_template.py:1564: the codes of the
    /// installed languages.
    #[tokio::test]
    async fn test_installed_lang_codes_reads_the_pairs() {
        let env = test_env(true, false);
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let codes = installed_lang_codes(&recs).await.expect("codes");
        assert_eq!(codes, vec!["en_US".to_string(), "fr_FR".to_string()]);
    }

    /// `companies=None` (chart_template.py:1566): the default branch searches
    /// the companies of the available template codes — the null cursor
    /// returns no rows — the `TranslationImporter` is constructed (its
    /// `Registry::get_or_new` is a blocking call, hence the multi-threaded
    /// runtime), and the call goes on to the untranslated-records gathering.
    /// Ignored on the null-cursor fixture for the same pool reason as the
    /// sibling test above.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "TranslationImporter::new resolves the fixture dbname through the live PostgreSQL pool (pool timeout on a no-DB machine); needs Registry::register or a detached-registry constructor"]
    async fn test_load_translations_searches_the_companies_of_the_templates() {
        let env = test_env(true, true);
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let err = recs
            .call("_load_translations", &[], &vals! {"langs": v!(["en_US"])})
            .await
            .expect_err("the untranslated-records gathering runs");
        assert!(
            format!("{err}").contains("_get_untranslated_translatable_template_model_records"),
            "{err}"
        );
    }

    /// `companies=None` with no `res.company` in the fixture registry: the
    /// default branch's `env['res.company']` lookup is the observable.
    #[tokio::test]
    #[should_panic(expected = "\"res.company\" not found in registry")]
    async fn test_load_translations_companies_branch_needs_res_company() {
        let env = test_env(true, false);
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        recs.call("_load_translations", &[], &vals! {"langs": v!(["en_US"])}).await.expect("call");
    }

    /// An unknown keyword argument is a `TypeError`-like error (`p.done()`).
    #[tokio::test]
    async fn test_load_translations_rejects_unexpected_arguments() {
        let env = test_env(true, true);
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let err = recs
            .call("_load_translations", &[], &vals! {"unexpected": v!(1)})
            .await
            .expect_err("unexpected keyword argument");
        assert!(err.to_string().contains("got unexpected argument"), "{err}");
    }

    /// `defs()` lists the pure extension.
    #[test]
    fn test_defs_lists_the_extension() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].module(), "account");
        assert_eq!(defs[0].meta().name, None);
        assert_eq!(defs[0].meta().inherit, vec!["account.chart.template".to_string()]);
    }
}
