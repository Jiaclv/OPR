//! Port of `odoo/addons/account/models/chart_template.py` lines 1-88 (unit
//! account-mdl-chart_template): the module-level constants (`TEMPLATE_MODELS`,
//! `TEMPLATE_DATA_KEYS`, `TAX_TAG_DELIMITER`, `SYSCOHADA_LIST`,
//! `CHART_TEMPLATE_COUNTRY_FALLBACK`) and the three module-level functions
//! (`get_python_translation`, `preserve_existing_tags_on_taxes` and the
//! `@template` decorator factory).
//!
//! `class AccountChartTemplate(models.AbstractModel)` starts at line 91: the
//! defining part (L91-1553) is ported by unit account-mdl-chart_template_2
//! (`chart_template_2.rs`), the `_load_translations` tail (L1555-1614) by unit
//! account-mdl-chart_template_3 (`chart_template_3.rs`). The Python imports of
//! lines 1-18 belong to the parts that use them; each sibling imports the Rust
//! crates its range needs. This range declares no model class, so `defs()`
//! registers nothing.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Module constants (chart_template.py:22-54).
// ---------------------------------------------------------------------------

/// `TEMPLATE_MODELS` (chart_template.py:22-29): the models a chart template
/// contributes records for. `_get_chart_template_data` sorts its model groups
/// in this order (chart_template.py:866-869, unit
/// account-mdl-chart_template_2), and the translation loaders walk the same
/// list (chart_template.py:1483).
pub const TEMPLATE_MODELS: &[&str] = &[
    "account.account",
    "account.fiscal.position",
    "account.tax.group",
    "account.tax",
    "account.journal",
    "account.reconcile.model",
];

/// `TEMPLATE_DATA_KEYS` (chart_template.py:31): the only keys the
/// `template_data` section of a chart template may carry; `_pre_load_data`
/// raises (or silently drops) the others depending on the
/// `l10n_check_fields_complete` context key (chart_template.py:565-573, unit
/// account-mdl-chart_template_2). Python keeps a `frozenset`: the entries
/// carry no order.
pub const TEMPLATE_DATA_KEYS: &[&str] =
    &["name", "country", "code_digits", "parent", "sequence", "visible"];

/// `TAX_TAG_DELIMITER` (chart_template.py:33): joins the xml_ids of several
/// tags carried by one template value (`_get_tag_mapper` /
/// `_deref_account_tags`, chart_template.py:1292-1349, unit
/// account-mdl-chart_template_2).
pub const TAX_TAG_DELIMITER: &str = "||";

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `SYSCOHADA_LIST` (chart_template.py:35-36): the country codes of the
/// SYSCOHADA localizations; the SYSCOHADA templates build their country
/// mapping from it.
pub const SYSCOHADA_LIST: &[&str] = &[
    "BJ", "BF", "CM", "CF", "KM", "CG", "CI", "GA", "GN", "GW", "GQ", "ML", "NE", "CD", "SN", "TD", "TG",
];

/// `CHART_TEMPLATE_COUNTRY_FALLBACK` (chart_template.py:38-54): territories
/// that don't have their own fiscal localization and whose chart of accounts
/// should default to their parent country's template. French DROM-COM
/// territories all use the French PCG. `_select_chart_template`
/// (chart_template.py:154, unit account-mdl-chart_template_2) looks a country
/// code up in it.
pub const CHART_TEMPLATE_COUNTRY_FALLBACK: &[(&str, &str)] = &[
    ("gp", "fr"),
    ("mq", "fr"),
    ("re", "fr"),
    ("gf", "fr"),
    ("yt", "fr"),
    ("bl", "fr"),
    ("mf", "fr"),
    ("pm", "fr"),
    ("pf", "fr"),
    ("wf", "fr"),
    ("tf", "fr"),
    ("nc", "fr"),
];

// ---------------------------------------------------------------------------
// `get_python_translation` (chart_template.py:57-61).
// ---------------------------------------------------------------------------

/// `get_python_translation(module, lang, value)` (chart_template.py:57-61):
/// the code translation of ``value`` for ``module`` and ``lang``, falling back
/// on the generic locale (i.e. `fr` instead of `fr_BE`) when the locale has no
/// translation. Returns `None` when neither locale translates the value.
pub fn get_python_translation(module: &str, lang: &str, value: &str) -> OdooResult<Option<String>> {
    // Python:
    //     value_translated = code_translations.get_python_translations(module, lang).get(value)
    //     if not value_translated:  # manage generic locale (i.e. `fr` instead of `fr_BE`)
    //         value_translated = code_translations.get_python_translations(module, lang.split('_')[0]).get(value)
    //     return value_translated
    let code_translations = odoo_modules::translate_io::code::code_translations();
    let value_translated = code_translations.get_python_translations(module, lang)?.get(value).cloned();
    // manage generic locale (i.e. `fr` instead of `fr_BE`)
    let value_translated = match value_translated {
        Some(translated) if !translated.is_empty() => Some(translated),
        _ => {
            let generic_lang = lang.split('_').next().unwrap_or(lang);
            code_translations.get_python_translations(module, generic_lang)?.get(value).cloned()
        }
    };
    Ok(value_translated)
}

// ---------------------------------------------------------------------------
// `preserve_existing_tags_on_taxes` (chart_template.py:64-68).
// ---------------------------------------------------------------------------

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `preserve_existing_tags_on_taxes(env, module)` (chart_template.py:64-68):
/// a utility function used to preserve existing previous tags during upgrade
/// of the module — the `account.account.tag` xml records of ``module`` are set
/// `noupdate`, so re-loading the module keeps the tags the users attached
/// taxes to.
pub async fn preserve_existing_tags_on_taxes(env: &Environment, module: &str) -> OdooResult<()> {
    let xml_records = env
        .model("ir.model.data")
        .search(
            &v!([v!(["model", "=", "account.account.tag"]), v!(["module", "like", module])]),
            0,
            None,
            None,
        )
        .await?;
    if !xml_records.is_empty() {
        env.cr()
            .execute(
                "update ir_model_data set noupdate = TRUE where id in %s",
                &[Value::Tuple(xml_records.int_ids()?.into_iter().map(Value::Int).collect())],
            )
            .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The `@template` decorator (chart_template.py:71-88).
// ---------------------------------------------------------------------------

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The future a template function resolves to: the data it contributes for its
/// template — a dict `{xml_id: values}` (or the `template_data` dict), or
/// `null` for Python's `None`.
pub type BoxedTemplateFuture<'a> = Pin<Box<dyn Future<Output = OdooResult<Value>> + Send + 'a>>;

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// A template function declared in the `fn(self)` shape: the wrapped function
/// of a `@template(...)` decorator that carries a template code. The Python
/// wrapper leaves exactly the recordset argument (`args[:1]`,
/// chart_template.py:77).
pub type UnaryTemplateFn = for<'a> fn(&'a Records) -> BoxedTemplateFuture<'a>;

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The function the loaders call, in the `wrapper(self, template_code)` shape
/// of `_get_chart_template_model_data` / `_get_chart_template_data`
/// (chart_template.py:854, 875, unit account-mdl-chart_template_2). Functions
/// decorated *with* a template code ignore the second argument — the Python
/// wrapper drops it (chart_template.py:77); the generic `@template()`
/// decorator passes it through.
pub type TemplateFn = Box<dyn for<'a> Fn(&'a Records, &'a Value) -> BoxedTemplateFuture<'a> + Send + Sync>;

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// A function decorated with `@template(...)` (chart_template.py:71-88).
///
/// Python attaches the attributes to the wrapper function itself
/// (`wrapper._module`, `wrapper._l10n_template`); the port has no function
/// objects, so the attributes travel in this struct next to the wrapper. The
/// registry side (`_template_register`, chart_template.py:96-115, unit
/// account-mdl-chart_template_2) groups the functions by `(demo, template,
/// model)` and reads `_module` for the code translations
/// (chart_template.py:873, 886).
pub struct TemplateFunc {
    /// `_module` (chart_template.py:85): the module the function originates
    /// from, used for code translations. Python derives it with
    /// `get_resource_from_path(func.__globals__['__file__'])[0]`, defaulting
    /// to `'account'`; the port has no function globals, so the decoration
    /// site names the addon.
    pub module: &'static str,
    /// `_l10n_template[0]` (chart_template.py:86): the template code of the
    /// decorator, or `null` for the generic `@template()` decorator.
    pub template: Value,
    /// `_l10n_template[1]` (chart_template.py:86): the model the function
    /// contributes data for; the Python default is `'template_data'`.
    pub model: &'static str,
    /// `_l10n_template[2]` (chart_template.py:86): whether the function
    /// contributes demo data (`_template_register` keys on it,
    /// chart_template.py:99).
    pub demo: bool,
    /// The wrapper function, in the shape the loaders call it
    /// (`wrapper(self, template_code)`).
    pub func: TemplateFn,
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
impl TemplateFunc {
    /// Call the decorated function the way the loaders do, as
    /// `func(self, template_code)` (chart_template.py:854, 875). The Python
    /// wrapper (chart_template.py:73-78) drops the template-code argument and
    /// the keyword arguments when the decorator carries a template code, so
    /// the wrapped function runs as `func(self)`.
    pub async fn call(&self, recs: &Records, template_code: &Value) -> OdooResult<Value> {
        (self.func)(recs, template_code).await
    }
}
#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units

/// `template(template=None, model='template_data', *, demo=False)`
/// (chart_template.py:71-88) applied to a function declared as `fn(recs)` —
/// the shape the Python wrapper leaves (L77: the decorator carries the
/// template code, the wrapper drops the call's). ``module`` is the addon the
/// function originates from (Python: `get_resource_from_path` of its source
/// file, defaulting to `'account'`).
pub fn template(
    func: UnaryTemplateFn,
    template: Value,
    model: Option<&'static str>,
    demo: bool,
    module: &'static str,
) -> TemplateFunc {
    TemplateFunc {
        module,
        template,
        model: model.unwrap_or("template_data"),
        demo,
        func: Box::new(move |recs, _template_code| Box::pin(func(recs))),
    }
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The generic `@template()` decorator (chart_template.py:71-88 with
/// `template=None`): the wrapper passes its arguments through (L73-78 keeps
/// them when the decorator has no code), so the wrapped function is declared
/// in the `(recs, template_code)` shape. No module of the tree uses this form
/// today; it is kept for the decorator's `template=None` behavior.
pub fn template_generic(func: TemplateFn, module: &'static str) -> TemplateFunc {
    TemplateFunc { module, template: Value::Null, model: "template_data", demo: false, func }
}

/// The model classes of this file, in the order of the Python file: lines
/// 1-88 declare no model class (`class AccountChartTemplate` starts at line
/// 91, unit account-mdl-chart_template_2), so this unit registers nothing.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Tests: the constant tables and the decorator machinery, on a null cursor
// (`Cursor::null`: every statement succeeds and queries return no rows —
// these tests exercise control flow, not SQL; anything needing a real
// database is not covered).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;

    use odoo::init::SUPERUSER_ID;
    use odoo::sql_db::Cursor;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the base method chains on a class, like the registry
    /// composition does.
    fn install_base_methods(mut class: ModelClass) -> ModelClass {
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            let name = method.name.to_string();
            chains.entry(name).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    /// A minimal class for ``name`` (id + the given fields, base methods
    /// installed), for the models the functions touch.
    fn stub_class(name: &str, fields: Vec<FieldDef>) -> ModelClass {
        let mut class = ModelClass::new(name, ModelMeta::new(name));
        class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
        for field in fields {
            class.fields.insert(field.name.clone(), defined(name, field));
        }
        install_base_methods(class)
    }

    /// A registry with a stub `account.chart.template` class and the
    /// `ir.model.data` fields `preserve_existing_tags_on_taxes` searches on,
    /// on a null-cursor superuser environment.
    fn test_env() -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model(
            "account.chart.template",
            Arc::new(ModelClass::new(
                "account.chart.template",
                ModelMeta::extending(&["account.chart.template"]),
            )),
        );
        registry.set_model(
            "ir.model.data",
            Arc::new(stub_class(
                "ir.model.data",
                vec![FieldDef::char("model").store(true), FieldDef::char("module").store(true)],
            )),
        );
        Environment::new(
            Cursor::null("test_db"),
            SUPERUSER_ID,
            Object::new(),
            true,
            Arc::new(registry),
        )
        .expect("environment")
    }

    /// A stub template function: ignores the recordset, returns the data dict
    /// a `@template` function contributes.
    fn stub_template_data(_recs: &Records) -> BoxedTemplateFuture<'_> {
        Box::pin(async { Ok(v!({"a1": v!({"name": "A1"})})) })
    }

    /// A stub function in the pass-through shape (`@template()`): echoes the
    /// template code it is called with.
    fn stub_with_code<'a>(recs: &'a Records, template_code: &'a Value) -> BoxedTemplateFuture<'a> {
        let code = template_code.clone();
        Box::pin(async move {
            let _ = recs;
            Ok(code)
        })
    }

    /// `TEMPLATE_MODELS` is the Python tuple, in order (chart_template.py:22-29).
    #[test]
    fn test_template_models_matches_the_python_tuple() {
        assert_eq!(
            TEMPLATE_MODELS,
            &[
                "account.account",
                "account.fiscal.position",
                "account.tax.group",
                "account.tax",
                "account.journal",
                "account.reconcile.model",
            ],
        );
    }

    /// `TEMPLATE_DATA_KEYS` carries the keys of the Python frozenset
    /// (chart_template.py:31).
    #[test]
    fn test_template_data_keys_matches_the_python_frozenset() {
        let keys = TEMPLATE_DATA_KEYS;
        assert_eq!(keys.len(), 6);
        for key in ["name", "country", "code_digits", "parent", "sequence", "visible"] {
            assert!(keys.contains(&key), "{key}");
        }
    }

    /// `TAX_TAG_DELIMITER` (chart_template.py:33) and `SYSCOHADA_LIST`
    /// (chart_template.py:35-36) match the Python values.
    #[test]
    fn test_tax_tag_delimiter_and_syscohada_list() {
        assert_eq!(TAX_TAG_DELIMITER, "||");
        assert_eq!(
            SYSCOHADA_LIST,
            &[
                "BJ", "BF", "CM", "CF", "KM", "CG", "CI", "GA", "GN", "GW", "GQ", "ML", "NE", "CD", "SN", "TD",
                "TG",
            ],
        );
    }

    /// `CHART_TEMPLATE_COUNTRY_FALLBACK` maps the French DROM-COM territories
    /// (and the other territories of the Python dict) to their parent country
    /// (chart_template.py:41-54).
    #[test]
    fn test_chart_template_country_fallback_matches_the_python_dict() {
        assert_eq!(
            CHART_TEMPLATE_COUNTRY_FALLBACK,
            &[
                ("gp", "fr"),
                ("mq", "fr"),
                ("re", "fr"),
                ("gf", "fr"),
                ("yt", "fr"),
                ("bl", "fr"),
                ("mf", "fr"),
                ("pm", "fr"),
                ("pf", "fr"),
                ("wf", "fr"),
                ("tf", "fr"),
                ("nc", "fr"),
            ],
        );
    }

    /// The attributes the decorator attaches (chart_template.py:85-86):
    /// `_module` and `_l10n_template = (template, model, demo)`.
    #[test]
    fn test_template_decorator_attributes() {
        let func = template(
            stub_template_data,
            v!("be"),
            Some("res.company"),
            false,
            "l10n_be",
        );
        assert_eq!(func.module, "l10n_be");
        assert_eq!(func.template, v!("be"));
        assert_eq!(func.model, "res.company");
        assert!(!func.demo);
    }

    /// The decorator's Python defaults: `model='template_data'`, `demo=False`,
    /// and `template=None` for the generic decorator.
    #[test]
    fn test_template_decorator_defaults() {
        let func = template(stub_template_data, Value::Null, None, false, "account");
        assert!(func.template.is_null());
        assert_eq!(func.model, "template_data");
        assert!(!func.demo);
    }

    /// `@template('be')`: calling the wrapper as the loaders do
    /// (`wrapper(self, template_code)`, chart_template.py:854) drops the
    /// template code argument — the wrapped function runs as `func(self)`
    /// (chart_template.py:77).
    #[tokio::test]
    async fn test_template_wrapper_drops_the_template_code() {
        let env = test_env();
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let func = template(stub_template_data, v!("be"), None, false, "l10n_be");
        let data = func.call(&recs, &v!("be")).await.expect("call");
        assert_eq!(data, v!({"a1": v!({"name": "A1"})}));
    }

    /// `@template()` (the generic decorator): the wrapper passes the template
    /// code through (chart_template.py:73-78 keeps the arguments when the
    /// decorator has no code).
    #[tokio::test]
    async fn test_template_generic_passes_the_template_code_through() {
        let env = test_env();
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let func = template_generic(Box::new(stub_with_code), "account");
        assert!(func.template.is_null());
        assert_eq!(func.model, "template_data");
        let code = func.call(&recs, &v!("generic_coa")).await.expect("call");
        assert_eq!(code, v!("generic_coa"));
    }

    /// `preserve_existing_tags_on_taxes` (chart_template.py:64-68): with no
    /// `account.account.tag` records of the module (the null cursor returns no
    /// rows), nothing is updated and the function succeeds.
    #[tokio::test]
    async fn test_preserve_existing_tags_without_records() {
        let env = test_env();
        preserve_existing_tags_on_taxes(&env, "l10n_be").await.expect("preserve");
    }

    /// `preserve_existing_tags_on_taxes` with existing tag records of the
    /// module: the `noupdate` update runs on a real database.
    #[tokio::test]
    #[ignore = "needs PostgreSQL"]
    async fn test_preserve_existing_tags_updates_noupdate() {
        let env = test_env();
        // the caller is expected to have created `account.account.tag`
        // ir.model.data records of the module beforehand
        preserve_existing_tags_on_taxes(&env, "l10n_be").await.expect("preserve");
    }

    /// `defs()` registers nothing: the range declares no model class.
    #[test]
    fn test_defs_is_empty() {
        assert!(defs().is_empty());
    }
}
