//! Port of `odoo/addons/account/models/chart_template.py` lines 91-1553
//! (unit account-mdl-chart_template_2): the `AccountChartTemplate` abstract
//! model (`account.chart.template`) — the definition class and the first part
//! of its methods: the template selection, the loading of a chart of accounts
//! (`try_loading`, `_load`, `_load_data`...), the root `@template` functions,
//! the tooling (`company_xmlid`, `ref`, `_parse_csv`...) and the translation
//! helpers.
//!
//! `_load_translations` (chart_template.py:1555) is part of unit
//! account-mdl-chart_template_3 (`chart_template_3.rs`, a pure extension of
//! this class); the module-level constants and helpers of lines 1-88 belong to
//! unit account-mdl-chart_template (`chart_template.rs`). The constants this
//! range uses are transcribed below — see "For the integrator" in the status
//! file.
//!
//! The method bodies live in the submodules next to this file:
//! [`template_register`] (the `@template` decorator machinery and the root
//! template functions), [`selection`] (the template selection),
//! [`loading`] (the `try_loading`/`_load` entry points), [`pre_load`] (the
//! data pre-processing), [`load_data`] (`_load_data`), [`post_load`] (the
//! post-load setup, the utility bank accounts and the foreign taxes),
//! [`data`] (the template data gathering and the xmlid helpers), [`csv_data`]
//! (the CSV parsing and the tax tags) and [`translation`] (the translation
//! helpers).

#[path = "chart_template_2/template_register.rs"]
pub mod template_register;
#[path = "chart_template_2/selection.rs"]
pub mod selection;
#[path = "chart_template_2/loading.rs"]
pub mod loading;
#[path = "chart_template_2/pre_load.rs"]
pub mod pre_load;
#[path = "chart_template_2/load_data.rs"]
pub mod load_data;
#[path = "chart_template_2/post_load.rs"]
pub mod post_load;
#[path = "chart_template_2/data.rs"]
pub mod data;
#[path = "chart_template_2/csv_data.rs"]
pub mod csv_data;
#[path = "chart_template_2/translation.rs"]
pub mod translation;

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use csv_data::{_deref_account_tags, _parse_csv};
use data::{
    _get_chart_template_data, _get_chart_template_model_data, company_xmlid, ref_,
};
use load_data::_load_data;
use loading::{_install_demo, _load, _load_pre_defined_data, try_loading};
use post_load::{
    _create_foreign_account, _create_outstanding_accounts, _get_account_parent_id,
    _get_account_parent_xmlid, _get_accounts_data_values, _get_bank_fees_reco_account,
    _get_template_models, _instantiate_foreign_taxes, _post_load_data, _setup_utility_bank_accounts,
};
use pre_load::{_pre_load_data, _pre_reload_data};
use selection::{
    _get_chart_template_mapping, _get_parent_template, _guess_chart_template, _select_chart_template,
};
use template_register::{
    _get_account_account, _get_account_fiscal_position, _get_account_journal,
    _get_account_reconcile_model, _get_account_res_company, _get_account_tax, _get_account_tax_group,
    _post_model_setup__,
};
use translation::{
    _get_field_translation, _get_translatable_template_model_fields,
    _get_untranslatable_fields_target_language, _get_untranslatable_fields_to_translate,
    _get_untranslated_translatable_template_model_records,
};

// ---------------------------------------------------------------------------
// Module constants of chart_template.py used by this range. They live in the
// Python file above the class (lines 22-54, unit account-mdl-chart_template);
// they are transcribed here because the unit crates cannot see each other —
// see "For the integrator" in the status file.
// ---------------------------------------------------------------------------

/// `TEMPLATE_MODELS` (chart_template.py:22): the models the chart templates
/// fill, in the order `_get_chart_template_data` iterates them.
pub(crate) const TEMPLATE_MODELS: &[&str] = &[
    "account.account",
    "account.fiscal.position",
    "account.tax.group",
    "account.tax",
    "account.journal",
    "account.reconcile.model",
];

/// `TEMPLATE_DATA_KEYS` (chart_template.py:31): the only keys a
/// `template_data` section may carry (a `frozenset` in Python).
pub(crate) const TEMPLATE_DATA_KEYS: &[&str] =
    &["name", "country", "code_digits", "parent", "sequence", "visible"];

/// `TAX_TAG_DELIMITER` (chart_template.py:33): the separator of the tag names
/// a tax repartition line template carries.
pub(crate) const TAX_TAG_DELIMITER: &str = "||";

/// `CHART_TEMPLATE_COUNTRY_FALLBACK` (chart_template.py:41): territories
/// that don't have their own fiscal localization and whose chart of accounts
/// should default to their parent country's template. French DROM-COM
/// territories all use the French PCG.
pub(crate) const CHART_TEMPLATE_COUNTRY_FALLBACK: &[(&str, &str)] = &[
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
// Helpers shared by the submodules: the dynamic-call plumbing (a recordset
// travels through a dynamic call as ids, contract §14) and the KeyError-style
// accessors of the template data dicts.
// ---------------------------------------------------------------------------

/// `_logger = logging.getLogger(__name__)` (chart_template.py:20).
pub(crate) fn logger() -> odoo::netsvc::Logger {
    odoo::netsvc::Logger::new("odoo.addons.account.models.chart_template")
}

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64().ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The id of a many2one target as the `Value` a vals dict carries (`False`
/// for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The recordset a dynamic-call value stands for (ids read back on the given
/// model, the RPC shape of a recordset; a falsy value gives an empty one).
pub(crate) fn recs_of_value(value: &Value, recs: &Records, model: &str) -> Records {
    recs.env().model(model).browse(ids_of_value(value))
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// `await call` + [`into_value`].
pub(crate) async fn call_value(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Value> {
    Ok(into_value(recs.call(method, args, kwargs).await?))
}

/// The dict a dynamic call returned.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The recordset a dynamic call returned.
pub(crate) fn ret_recs(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// `rec.field` on a possibly-empty recordset: an empty recordset reads every
/// field as the falsy `False` in Python; the port's `get` requires a record.
pub(crate) async fn field_or_false(recs: &Records, fname: &str) -> OdooResult<Value> {
    if recs.is_empty() {
        return Ok(Value::Bool(false));
    }
    recs.get(fname).await
}

/// `d[key]` — an internal error where Python would raise `KeyError`.
pub(crate) fn require_key<'a>(object: &'a Object, key: &str) -> OdooResult<&'a Value> {
    object
        .get(key)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
}

/// `data[model]` as a mutable `{xml_id: values}` dict.
pub(crate) fn data_records_mut<'a>(data: &'a mut Object, model: &str) -> OdooResult<&'a mut Object> {
    if !data.contains_key(model) {
        return Err(OdooError::internal(format!("KeyError: {model:?}")));
    }
    data.get_mut(model)
        .expect("checked above")
        .as_object_mut()
        .ok_or_else(|| OdooError::internal(format!("{model:?} data is not a dict")))
}

/// `data[model][xmlid]` as a mutable values dict.
pub(crate) fn record_values_mut<'a>(
    data: &'a mut Object,
    model: &str,
    xmlid: &str,
) -> OdooResult<&'a mut Object> {
    data_records_mut(data, model)?
        .get_mut(xmlid)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {xmlid:?}")))
}

/// `d[k] = d.pop(k)`: move the key of an `Object` to the end, like the Python
/// dict reassignments of `_get_chart_template_data` do.
pub(crate) fn object_move_to_end(object: &mut Object, key: &str) {
    if let Some(value) = object.shift_remove(key) {
        object.insert(key.to_string(), value);
    }
}

/// The command codes of `odoo.orm.commands.Command` (`command in
/// tuple(Command)` in Python): the first element of a command triple.
pub(crate) fn is_command_code(code: i64) -> bool {
    (0..=6).contains(&code)
}

/// The `(command, id, values)` triple a command `Value` stands for.
pub(crate) fn command_parts(value: &Value) -> Option<(i64, &Value, Option<&Object>)> {
    let items = value.as_slice()?;
    let command = items.first()?.as_i64()?;
    let id = items.get(1)?;
    let values = items.get(2).and_then(Value::as_object);
    Some((command, id, values))
}

/// `{fname: value}` filtered to the given field names, `None` when everything
/// was filtered out (the dict-comprehension walrus of
/// `_load_pre_defined_data`, chart_template.py:1417).
pub(crate) fn filtered_vals(values: &Object, fnames: &Value) -> Option<Object> {
    let mut filtered = Object::new();
    if let Some(fnames) = fnames.as_slice() {
        for (fname, value) in values {
            if fnames.iter().any(|f| f.as_str() == Some(fname.as_str())) {
                filtered.insert(fname.clone(), value.clone());
            }
        }
    }
    if filtered.is_empty() {
        None
    } else {
        Some(filtered)
    }
}

// ---------------------------------------------------------------------------
// `AccountChartTemplate` (chart_template.py:91).
// ---------------------------------------------------------------------------

/// `class AccountChartTemplate(models.AbstractModel)` (chart_template.py:91):
/// `_name = 'account.chart.template'`, `_description = "Account Chart
/// Template"`. An abstract model holding the whole chart-template machinery;
/// it defines no field.
pub struct AccountChartTemplate;

impl ModelDef for AccountChartTemplate {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.chart.template") // _name
            .description("Account Chart Template") // _description
            .abstract_() // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new() // the Python class defines no field
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_post_model_setup__", _post_model_setup__),
            Method::new("_get_chart_template_mapping", _get_chart_template_mapping),
            Method::new("_select_chart_template", _select_chart_template),
            Method::new("_guess_chart_template", _guess_chart_template),
            Method::new("try_loading", try_loading),
            Method::new("_load", _load),
            Method::new("_install_demo", _install_demo).model(), // @api.model
            Method::new("_pre_reload_data", _pre_reload_data),
            Method::new("_pre_load_data", _pre_load_data),
            Method::new("_load_data", _load_data),
            Method::new("_post_load_data", _post_load_data),
            Method::new("_get_bank_fees_reco_account", _get_bank_fees_reco_account),
            Method::new("_get_chart_template_model_data", _get_chart_template_model_data),
            Method::new("_get_chart_template_data", _get_chart_template_data),
            Method::new("_get_account_parent_xmlid", _get_account_parent_xmlid),
            Method::new("_get_account_parent_id", _get_account_parent_id).model(), // @api.model
            Method::new("_get_accounts_data_values", _get_accounts_data_values),
            Method::new("_get_template_models", _get_template_models),
            Method::new("_setup_utility_bank_accounts", _setup_utility_bank_accounts),
            Method::new("_create_outstanding_accounts", _create_outstanding_accounts),
            Method::new("_create_foreign_account", _create_foreign_account).model(), // @api.model
            Method::new("_instantiate_foreign_taxes", _instantiate_foreign_taxes),
            // The root `@template` functions (chart_template.py:1162-1266)
            Method::new("_get_account_account", _get_account_account),
            Method::new("_get_account_tax_group", _get_account_tax_group),
            Method::new("_get_account_tax", _get_account_tax),
            Method::new("_get_account_fiscal_position", _get_account_fiscal_position),
            Method::new("_get_account_journal", _get_account_journal),
            Method::new("_get_account_res_company", _get_account_res_company),
            Method::new("_get_account_reconcile_model", _get_account_reconcile_model),
            // Tooling (chart_template.py:1272-1427)
            Method::new("company_xmlid", company_xmlid),
            Method::new("ref", ref_),
            Method::new("_get_parent_template", _get_parent_template),
            Method::new("_deref_account_tags", _deref_account_tags),
            Method::new("_parse_csv", _parse_csv),
            Method::new("_load_pre_defined_data", _load_pre_defined_data),
            // Translation (chart_template.py:1433-1553)
            Method::new(
                "_get_untranslatable_fields_target_language",
                _get_untranslatable_fields_target_language,
            ),
            Method::new(
                "_get_untranslatable_fields_to_translate",
                _get_untranslatable_fields_to_translate,
            ),
            Method::new(
                "_get_translatable_template_model_fields",
                _get_translatable_template_model_fields,
            ),
            Method::new(
                "_get_untranslated_translatable_template_model_records",
                _get_untranslated_translatable_template_model_records,
            ),
            Method::new("_get_field_translation", _get_field_translation),
        ]
    }
}

/// The model classes of this range of the Python file, in its order: the
/// `AccountChartTemplate` definition class only (`_load_translations` is the
/// pure extension of unit account-mdl-chart_template_3).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountChartTemplate)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;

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

    /// A minimal class with the given fields (set up), for the models the
    /// methods touch.
    fn stub_class(name: &str, fields: Vec<FieldDef>) -> ModelClass {
        let mut class = ModelClass::new(name, ModelMeta::new(name));
        for field in fields {
            class.fields.insert(field.name.clone(), defined(name, field));
        }
        class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
        install(class, Vec::new())
    }

    /// The chart template class of this unit, with its methods installed over
    /// the base ones.
    fn chart_template_class() -> ModelClass {
        let mut class = ModelClass::new("account.chart.template", AccountChartTemplate.meta());
        class.fields.insert("id".to_string(), defined("account.chart.template", FieldDef::id()));
        install(class, AccountChartTemplate.methods())
    }

    /// A registry with the chart template model and the stubs its light
    /// methods touch, on a null-cursor superuser environment.
    fn test_env(context: Object) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.chart.template", Arc::new(chart_template_class()));
        registry.set_model(
            "res.company",
            Arc::new(stub_class(
                "res.company",
                vec![FieldDef::many2one("parent_id", "res.company")],
            )),
        );
        for model in TEMPLATE_MODELS {
            registry.set_model(
                model,
                Arc::new(stub_class(
                    model,
                    vec![FieldDef::char("name").translate(true), FieldDef::char("code")],
                )),
            );
        }
        Environment::new(
            Cursor::null("test_db"),
            odoo::init::SUPERUSER_ID,
            context,
            true,
            Arc::new(registry),
        )
        .expect("environment")
    }

    /// `TEMPLATE_MODELS`, `TEMPLATE_DATA_KEYS`, `TAX_TAG_DELIMITER` and
    /// `CHART_TEMPLATE_COUNTRY_FALLBACK` match the Python module constants
    /// (chart_template.py:22-54).
    #[test]
    fn test_module_constants_match_the_python() {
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
        assert_eq!(
            TEMPLATE_DATA_KEYS,
            &["name", "country", "code_digits", "parent", "sequence", "visible"],
        );
        assert_eq!(TAX_TAG_DELIMITER, "||");
        assert_eq!(CHART_TEMPLATE_COUNTRY_FALLBACK.len(), 12);
        assert_eq!(CHART_TEMPLATE_COUNTRY_FALLBACK[0], ("gp", "fr"));
        assert_eq!(CHART_TEMPLATE_COUNTRY_FALLBACK[11], ("nc", "fr"));
        assert!(CHART_TEMPLATE_COUNTRY_FALLBACK.iter().all(|(_, parent)| *parent == "fr"));
    }

    /// The meta attributes of the class (chart_template.py:91-93) and the
    /// `defs()` list.
    #[test]
    fn test_meta_describes_the_abstract_class() {
        let def = AccountChartTemplate;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("account.chart.template"));
        assert_eq!(meta.description.as_deref(), Some("Account Chart Template"));
        assert!(meta.abstract_);
        assert!(!meta.transient);
        assert!(def.fields().is_empty());
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().name.as_deref(), Some("account.chart.template"));
    }

    /// Every method of the Python range is registered on the class, with the
    /// `@api.model` decorators of the Python source.
    #[test]
    fn test_methods_are_registered_with_their_decorators() {
        let methods = AccountChartTemplate.methods();
        let by_name = |name: &str| methods.iter().find(|m| m.name == name).expect("method");
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        for expected in [
            "_post_model_setup__",
            "_get_chart_template_mapping",
            "_select_chart_template",
            "_guess_chart_template",
            "try_loading",
            "_load",
            "_install_demo",
            "_pre_reload_data",
            "_pre_load_data",
            "_load_data",
            "_post_load_data",
            "_get_bank_fees_reco_account",
            "_get_chart_template_model_data",
            "_get_chart_template_data",
            "_get_account_parent_xmlid",
            "_get_account_parent_id",
            "_get_accounts_data_values",
            "_get_template_models",
            "_setup_utility_bank_accounts",
            "_create_outstanding_accounts",
            "_create_foreign_account",
            "_instantiate_foreign_taxes",
            "_get_account_account",
            "_get_account_tax_group",
            "_get_account_tax",
            "_get_account_fiscal_position",
            "_get_account_journal",
            "_get_account_res_company",
            "_get_account_reconcile_model",
            "company_xmlid",
            "ref",
            "_get_parent_template",
            "_deref_account_tags",
            "_parse_csv",
            "_load_pre_defined_data",
            "_get_untranslatable_fields_target_language",
            "_get_untranslatable_fields_to_translate",
            "_get_translatable_template_model_fields",
            "_get_untranslated_translatable_template_model_records",
            "_get_field_translation",
        ] {
            assert!(names.contains(&expected), "method {expected} is not registered");
        }
        // the @api.model decorators of the Python source (chart_template.py
        // 288, 897, 1013)
        assert!(by_name("_install_demo").flags.model);
        assert!(by_name("_get_account_parent_id").flags.model);
        assert!(by_name("_create_foreign_account").flags.model);
        // the other methods are plain methods
        assert!(!by_name("try_loading").flags.model);
        assert!(!by_name("_load").flags.model);
    }

    /// `company_xmlid` (chart_template.py:1272): an xml_id containing a dot
    /// is returned as is; a bare name is prefixed with the company id.
    #[tokio::test]
    async fn test_company_xmlid() {
        let env = test_env(vals! {"allowed_company_ids": v!([3])});
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);

        // `if '.' in xmlid: return xmlid`
        let ret = recs
            .call("company_xmlid", &[v!("l10n_xx.xxx")], &Object::new())
            .await
            .expect("company_xmlid");
        assert_eq!(into_value(ret), v!("l10n_xx.xxx"));

        // `f"account.{company.id}_{xmlid}"` on the env company
        let ret = recs
            .call("company_xmlid", &[v!("cash")], &Object::new())
            .await
            .expect("company_xmlid");
        assert_eq!(into_value(ret), v!("account.3_cash"));

        // ... or on the company given as parameter
        let kwargs = vals! {"company": v!(7)};
        let ret = recs.call("company_xmlid", &[v!("cash")], &kwargs).await.expect("company_xmlid");
        assert_eq!(into_value(ret), v!("account.7_cash"));
    }

    /// `ref` (chart_template.py:1278): the company xml_id with the root
    /// company fallback; not found and `raise_if_not_found=False` gives an
    /// empty recordset.
    #[tokio::test]
    async fn test_ref_not_found_is_empty() {
        /// A stub `_xmlid_to_res_model_res_id` answering "not found" (and
        /// raising like the Python source when `raise_if_not_found`).
        fn xmlid_to_res_model_res_id_stub<'a>(
            recs: &'a Records,
            args: &'a [Value],
            kwargs: &'a Object,
            _cx: &'a mut MethodCtx,
        ) -> odoo_orm::method::BoxedMethod<'a> {
            let raise = kwargs.get("raise_if_not_found").map(Value::is_truthy).unwrap_or(true);
            let xml_id = args.first().map(Value::to_string).unwrap_or_default();
            let _ = recs;
            Box::pin(async move {
                if raise {
                    Err(OdooError::internal(format!(
                        "ValueError: No record found for unique ID {xml_id}"
                    )))
                } else {
                    Ok(Ret::Value(v!(["", 0])))
                }
            })
        }

        let mut registry = Registry::init("test_db_ref", Vec::new());
        registry.set_model("account.chart.template", Arc::new(chart_template_class()));
        registry.set_model(
            "res.company",
            Arc::new(stub_class(
                "res.company",
                vec![FieldDef::many2one("root_id", "res.company")],
            )),
        );
        let imd = install(stub_class("ir.model.data", vec![]), vec![Method::new(
            "_xmlid_to_res_model_res_id",
            xmlid_to_res_model_res_id_stub,
        )]);
        registry.set_model("ir.model.data", Arc::new(imd));
        let env = Environment::new(
            Cursor::null("test_db_ref"),
            odoo::init::SUPERUSER_ID,
            vals! {"allowed_company_ids": v!([3])},
            true,
            Arc::new(registry),
        )
        .expect("environment");
        // seed the root_id of the env company (the null cursor has no rows)
        env.model("res.company")
            .browse(vec![Id::Db(3)])
            .update_cache(vals! {"root_id": v!(false)}, false)
            .await
            .expect("seed the company");
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);

        let ret = recs
            .call("ref", &[v!("nope"), v!(false)], &Object::new())
            .await
            .expect("ref");
        match ret {
            Ret::Records(not_found) => assert!(not_found.is_empty()),
            other => panic!("expected an empty recordset, got {other:?}"),
        }

        // `raise_if_not_found=True` (the default) raises
        let err = recs.call("ref", &[v!("nope")], &Object::new()).await.expect_err("ref raises");
        assert!(err.to_string().contains("nope"), "{err}");
    }

    /// `_get_untranslatable_fields_to_translate` (chart_template.py:1441) is
    /// the fixed dict of the Python source.
    #[tokio::test]
    async fn test_get_untranslatable_fields_to_translate() {
        let env = test_env(Object::new());
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let ret = recs
            .call("_get_untranslatable_fields_to_translate", &[], &Object::new())
            .await
            .expect("_get_untranslatable_fields_to_translate");
        let expected = vals! {"account.journal": v!(["code"])};
        assert_eq!(into_value(ret), Value::Object(expected));
    }

    /// `_get_translatable_template_model_fields` (chart_template.py:1454):
    /// for each template model, the fields with `translate=True`.
    #[tokio::test]
    async fn test_get_translatable_template_model_fields() {
        let env = test_env(Object::new());
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let ret = recs
            .call("_get_translatable_template_model_fields", &[], &Object::new())
            .await
            .expect("_get_translatable_template_model_fields");
        let fields = ret_object(ret, "x").expect("dict");
        // every model of TEMPLATE_MODELS is present; only the translated
        // `name` shows up (the stub `code` is not translated)
        assert_eq!(fields.len(), TEMPLATE_MODELS.len());
        for model in TEMPLATE_MODELS {
            let translated = fields.get(*model).and_then(Value::as_slice).expect("list");
            assert_eq!(translated.len(), 1, "{model}");
            assert_eq!(translated[0], v!("name"));
        }
    }

    /// `template_register()` (the `_template_register` property of the Python
    /// source): the root `@template` functions of this module are registered
    /// under their model, with `demo=False` and no template code.
    #[test]
    fn test_template_register_holds_the_root_functions() {
        let register = template_register::template_register();
        let root_models: Vec<&str> = register
            .iter()
            .filter(|func| !func.demo && func.template.is_none() && func.module == "account")
            .map(|func| func.model)
            .collect();
        for expected in [
            "account.account",
            "account.tax.group",
            "account.tax",
            "account.fiscal.position",
            "account.journal",
            "res.company",
            "account.reconcile.model",
        ] {
            assert!(root_models.contains(&expected), "missing root template function for {expected}");
        }
    }

    /// The `TemplateFunc` of a root function carries the decorator metadata
    /// (`_module`, the `_l10n_template` tuple).
    #[test]
    fn test_template_func_metadata() {
        let register = template_register::template_register();
        let journal = register
            .iter()
            .find(|func| func.model == "account.journal")
            .expect("the _get_account_journal template function");
        assert_eq!(journal.module, "account");
        assert_eq!(journal.template, None);
        assert!(!journal.demo);
    }

    /// `_get_untranslated_translatable_template_model_records`
    /// (chart_template.py:1460): no language or no company gives no row,
    /// before any query is built.
    #[tokio::test]
    async fn test_untranslated_records_without_langs_or_companies() {
        let env = test_env(Object::new());
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let ret = recs
            .call("_get_untranslated_translatable_template_model_records", &[v!([]), v!([1])], &Object::new())
            .await
            .expect("records");
        assert_eq!(into_value(ret), v!([]));
        let ret = recs
            .call(
                "_get_untranslated_translatable_template_model_records",
                &[v!(["fr_FR"]), v!([])],
                &Object::new(),
            )
            .await
            .expect("records");
        assert_eq!(into_value(ret), v!([]));
    }

    /// `filtered_vals` keeps only the wanted field names, and is `None` when
    /// everything was filtered out (the dict-comprehension walrus of
    /// `_load_pre_defined_data`, chart_template.py:1417).
    #[test]
    fn test_filtered_vals() {
        let values = vals! {"name": "x", "code": "y", "other": "z"};
        let fnames = v!(["name", "code"]);
        let filtered = filtered_vals(&values, &fnames).expect("some");
        assert_eq!(filtered.len(), 2);
        assert!(filtered.contains_key("name") && filtered.contains_key("code"));
        assert!(filtered_vals(&values, &v!([])).is_none());
    }

    /// `command_parts` reads a command triple; `is_command_code` mirrors
    /// `command in tuple(Command)`.
    #[test]
    fn test_command_parts() {
        let command = v!([0, 0, vals! {"name": "x"}]);
        let (code, id, values) = command_parts(&command).expect("parts");
        assert_eq!(code, 0);
        assert_eq!(*id, v!(0));
        assert_eq!(values.expect("values").get("name"), Some(&v!("x")));
        assert!(command_parts(&v!([6, 0, v!([1])])).is_some());
        assert!(command_parts(&v!("not-a-command")).is_none());
        assert!(is_command_code(6) && !is_command_code(7) && !is_command_code(-1));
    }
}
