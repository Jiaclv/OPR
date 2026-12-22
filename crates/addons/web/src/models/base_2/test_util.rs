//! Test fixtures shared by the submodules of `base_2` (compilation-tested
//! with `cfg(test)` only): models registered on a plain registry and a
//! detached environment, no database involved — the same pattern as the ORM
//! tests (`models_recordset.rs`, `models_translations.rs`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

/// Set the field up on its model (`Field._setup_attrs__`), like the registry
/// composition does.
pub(crate) fn defined(model: &str, field: FieldDef) -> FieldDef {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(model, &name);
    field
}

/// Install the base method chains on a class, plus the given extras —
/// most-derived first, like the registry composition (the extras stand for
/// the overrides this fixture provides).
pub(crate) fn install_base_methods_with(
    mut class: ModelClass,
    extras: &[(&'static str, odoo_orm::method::MethodFn)],
) -> ModelClass {
    // name -> implementations, insertion ordered (a small stand-in for an
    // IndexMap, which this crate does not depend on)
    let mut chains: Vec<(&'static str, Vec<Method>)> = Vec::new();
    let mut push_method = |name: &'static str, method: Method| {
        if let Some((_, methods)) = chains.iter_mut().find(|(key, _)| *key == name) {
            methods.push(method);
            return;
        }
        chains.push((name, vec![method]));
    };
    for (name, func) in extras {
        push_method(name, Method::new(name, *func));
    }
    for method in odoo_orm::models::base_model_methods() {
        push_method(method.name, method);
    }
    for (name, methods) in chains {
        class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(methods)));
    }
    class
}

method! {
    /// `res.lang.get_installed()` stand-in: the fixture's installed codes.
    async fn lang_get_installed(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!([v!(["en_US", "English (US)"])])))
    }
}

method! {
    /// `res.lang._get_data(code=...)` stand-in: the fixture `res.lang` data
    /// (`week_start='1'` = Monday, like the default language).
    async fn lang_get_data(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _code: String = p.get("code", String::new())?;
        p.done()?;
        Ok(Ret::Value(v!({
            "id": 1,
            "code": "en_US",
            "name": "English (US)",
            "active": true,
            "week_start": "1",
        })))
    }
}

method! {
    /// A method stand-in that does nothing (compute stubs).
    async fn dummy(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

method! {
    /// `ir.default._get_model_defaults(model_name)` stand-in: no defaults.
    async fn no_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// The `_onchange_name` stand-in: applies a value and returns a warning
    /// (the Python `{'value': ..., 'warning': ...}` return shape of an
    /// onchange method).
    async fn onchange_name_stub(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!({
            "value": v!({"state": "done"}),
            "warning": v!({"title": "Watch out", "message": "Name changed", "type": ""}),
        })))
    }
}

/// The `ir.default` model of the fixtures (no defaults stored).
pub(crate) fn ir_default_class() -> ModelClass {
    let mut class = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    class.fields.insert("id".into(), defined("ir.default", FieldDef::id()));
    install_base_methods_with(class, &[("_get_model_defaults", no_model_defaults)])
}

/// The `res.lang` model of the fixtures: `get_installed` and `_get_data`
/// return the fixture language.
pub(crate) fn res_lang_class() -> ModelClass {
    let mut class = ModelClass::new("res.lang", ModelMeta::new("res.lang"));
    class.fields.insert("id".into(), defined("res.lang", FieldDef::id()));
    class.fields.insert("code".into(), defined("res.lang", FieldDef::char("code")));
    class.fields.insert(
        "week_start".into(),
        defined(
            "res.lang",
            FieldDef::selection(
                "week_start",
                odoo_orm::fields::SelectionSpec::Static(vec![("1".into(), "Monday".into())]),
            ),
        ),
    );
    install_base_methods_with(class, &[("get_installed", lang_get_installed), ("_get_data", lang_get_data)])
}

/// The `res.company` model of the fixtures: `display_name` is readable from
/// the cache (the tests seed it with `seed_cache_value`).
pub(crate) fn res_company_class() -> ModelClass {
    let mut class = ModelClass::new("res.company", ModelMeta::new("res.company"));
    class.fields.insert("id".into(), defined("res.company", FieldDef::id()));
    class.fields.insert("name".into(), defined("res.company", FieldDef::char("name")));
    class
        .fields
        .insert("display_name".into(), defined("res.company", FieldDef::char("display_name")));
    install_base_methods_with(class, &[])
}

/// The `test.model` model of the fixtures: the fields the read-group and
/// snapshot tests group by or read.
///
/// `test.model(name, state, company_id, tag_ids, date, datetime, line_ids)`
/// and `test.line(name, model_id)`; `line_ids` is a one2many on
/// `test.line.model_id`.
pub(crate) fn test_model_class() -> ModelClass {
    use odoo_orm::fields::SelectionSpec;
    let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
    class.fields.insert("id".into(), defined("test.model", FieldDef::id()));
    class.fields.insert("name".into(), defined("test.model", FieldDef::char("name")));
    // every model carries a display_name field (the port adds it through the
    // composition; the fixture declares it)
    class
        .fields
        .insert("display_name".into(), defined("test.model", FieldDef::char("display_name")));
    class.fields.insert(
        "state".into(),
        defined(
            "test.model",
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![("draft".into(), "Draft".into()), ("done".into(), "Done".into())]),
            ),
        ),
    );
    class
        .fields
        .insert("company_id".into(), defined("test.model", FieldDef::many2one("company_id", "res.company")));
    class.fields.insert(
        "tag_ids".into(),
        defined("test.model", FieldDef::many2many("tag_ids", "res.company", "t1", "m", "c")),
    );
    class.fields.insert("date".into(), defined("test.model", FieldDef::date("date")));
    class.fields.insert("datetime".into(), defined("test.model", FieldDef::datetime("datetime")));
    class.fields.insert(
        "line_ids".into(),
        defined("test.model", FieldDef::one2many("line_ids", "test.line", "model_id")),
    );
    install_base_methods_with(class, &[("_compute_display_name", dummy)])
}

/// The `test.line` model of the fixtures.
pub(crate) fn test_line_class() -> ModelClass {
    let mut class = ModelClass::new("test.line", ModelMeta::new("test.line"));
    class.fields.insert("id".into(), defined("test.line", FieldDef::id()));
    class.fields.insert("name".into(), defined("test.line", FieldDef::char("name")));
    class
        .fields
        .insert("model_id".into(), defined("test.line", FieldDef::many2one("model_id", "test.model")));
    install_base_methods_with(class, &[("_compute_display_name", dummy)])
}

/// The fixture registry: `test.model`, `test.line`, `res.company`,
/// `res.lang` and `ir.default`.
pub(crate) fn fixture_registry() -> Arc<odoo_orm::registry::Registry> {
    let mut registry = odoo_orm::registry::Registry::init("test_db_web_base_2", Vec::new());
    registry.set_model("test.model", Arc::new(test_model_class()));
    registry.set_model("test.line", Arc::new(test_line_class()));
    registry.set_model("res.company", Arc::new(res_company_class()));
    registry.set_model("res.lang", Arc::new(res_lang_class()));
    registry.set_model("ir.default", Arc::new(ir_default_class()));
    Arc::new(registry)
}

/// The fixture registry of the onchange test: the models of
/// [`fixture_registry`], with the `onchange` driver of this unit installed
/// on `test.model` and an `@api.onchange('name')` method (`_onchange_name`).
pub(crate) fn onchange_fixture() -> (
    odoo_orm::environments::Environment,
    Arc<odoo_orm::model_class::ModelClass>,
) {
    use super::onchange;

    let mut registry = odoo_orm::registry::Registry::init("test_db_web_base_2_onchange", Vec::new());
    let mut class = install_base_methods_with(test_model_class(), &[
        ("onchange", onchange::onchange),
        ("onchange_batch", onchange::onchange_batch),
        ("_onchange_name", onchange_name_stub),
    ]);
    // `class.onchange_methods` is what the registry composition fills from
    // the `@api.onchange` flags; the fixture fills it by hand
    class.onchange_methods.insert("name".to_string(), vec!["_onchange_name"]);
    let class = Arc::new(class);
    registry.set_model("test.model", Arc::clone(&class));
    registry.set_model("test.line", Arc::new(test_line_class()));
    registry.set_model("res.company", Arc::new(res_company_class()));
    registry.set_model("res.lang", Arc::new(res_lang_class()));
    registry.set_model("ir.default", Arc::new(ir_default_class()));
    let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
    let recs = env.model("test.model").with_context(vals!({"lang": "en_US"}));
    (recs.env().clone(), class)
}

/// The fixture environment (a detached, superuser environment, with the
/// context language of the fixture installed — `get_lang` then resolves
/// through the context without touching the user's company chain).
pub(crate) fn fixture_env() -> odoo_orm::environments::Environment {
    let env = odoo_orm::environments::Environment::detached(fixture_registry());
    let recs = env.model("test.model").with_context(vals!({"lang": "en_US"}));
    recs.env().clone()
}

/// Seed a value in the cache of a record (the tests read it through
/// `record.get(...)`, which hits the cache without touching the database).
pub(crate) async fn seed_cache_value(record: &Records, field_name: &str, value: Value) {
    let field = record.class().get_field(field_name).expect("field exists").clone();
    record.env().cache().set(record, &field, value, false).await.expect("cache set");
}
