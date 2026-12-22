//! No-database test fixtures of the unit: a registry holding the composed
//! `ir.actions.server` class of this unit, plus the stub comodels its methods
//! read (`ir.model`, `ir.model.fields`, `ir.model.fields.selection`,
//! `res.partner`). The records are new ids whose fields are primed in the
//! cache, so nothing ever queries the database.

use std::collections::BTreeMap;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::NewId;
use odoo_orm::method::Method;
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::IrActionsServer;

/// A minimal `block_on` for the async tests of the unit: the scratch unit
/// crate was generated without an async-runtime dev-dependency, and every
/// fixture future resolves on its first poll (the values live in the field
/// cache, nothing touches the database).
pub(crate) fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    // `std::task::Waker::noop()`: the futures below never wait on a waker
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    match std::pin::pin!(fut).poll(&mut cx) {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => panic!("the fixture futures are not supposed to yield"),
    }
}

/// The id of the stub `ir.model` record standing for res.partner.
pub(crate) const PARTNER_MODEL_ID: i64 = 11;
/// The stub `ir.model.fields` records, one per field type the tests need.
pub(crate) const CHAR_FIELD_ID: i64 = 21;
pub(crate) const BOOLEAN_FIELD_ID: i64 = 22;
pub(crate) const M2O_FIELD_ID: i64 = 23;
pub(crate) const FLOAT_FIELD_ID: i64 = 25;
pub(crate) const HTML_FIELD_ID: i64 = 26;
pub(crate) const M2M_FIELD_ID: i64 = 27;
/// The id of the stub `ir.model.fields.selection` record.
pub(crate) const SELECTION_VALUE_ID: i64 = 31;

odoo_orm::method! {
    /// Test stub of `ir.model.fields.get_field_selection`: no translations.
    async fn get_field_selection(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

odoo_orm::method! {
    /// Test stub of `exists` (orm/models.py): the stub records always exist,
    /// so the `Reference.convert_to_cache` of `resource_ref` values works.
    async fn stub_exists(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
        Ok(Ret::Records(recs.clone()))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.default._get_model_defaults`: no defaults, so the
    /// `default_get` fallback of unprimed field reads returns `False`/null
    /// like an empty database would.
    async fn _get_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

/// A stub model class with the given fields.
fn stub_class(name: &str, fields: Vec<FieldDef>) -> ModelClass {
    let mut class = ModelClass::new(name, ModelMeta::new(name));
    for mut field in fields {
        let field_name = field.name.clone();
        field.setup_attrs(name, &field_name);
        class.fields.insert(field_name.clone(), field);
    }
    class
}

fn field_stub(id: i64, name: &str, ttype: &str) -> (i64, Object) {
    let mut vals = Object::new();
    vals.insert("id".to_string(), Value::Int(id));
    vals.insert("name".to_string(), Value::from(name));
    vals.insert("ttype".to_string(), Value::from(ttype));
    vals.insert("field_description".to_string(), Value::from(name));
    vals.insert("model".to_string(), v!("res.partner"));
    vals.insert("relation".to_string(), null);
    (id, vals)
}

/// The registry of the fixture: this unit's `ir.actions.server` class and the
/// stub comodels. When ``readonly_sensible_fields`` is set, the sensible
/// default fields of the `res.partner` stub are readonly (for
/// `_default_update_path`).
fn registry_with(readonly_sensible_fields: bool) -> Registry {
    let mut registry = Registry::init("test_db_ir_actions_server", Vec::new());

    // ir.actions.server: the composed class of this unit (all its fields, its
    // methods grouped into chains)
    let mut class = ModelClass::new("ir.actions.server", IrActionsServer.meta());
    for mut field in IrActionsServer.fields() {
        let field_name = field.name.clone();
        field.setup_attrs("ir.actions.server", &field_name);
        class.fields.insert(field_name.clone(), field);
    }
    let mut by_name: BTreeMap<&'static str, Vec<Method>> = BTreeMap::new();
    for method in IrActionsServer.methods() {
        by_name.entry(method.name).or_default().push(method);
    }
    for (name, chain) in by_name {
        class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(chain)));
    }
    registry.set_model("ir.actions.server", Arc::new(class));

    // ir.model: the model stubs the actions point at
    registry.set_model(
        "ir.model",
        Arc::new(stub_class("ir.model", vec![FieldDef::char("model"), FieldDef::char("name")])),
    );
    // ir.model.fields: one stub record per field type
    let mut ir_model_fields = stub_class(
        "ir.model.fields",
        vec![
            FieldDef::char("name"),
            FieldDef::char("ttype"),
            FieldDef::char("field_description"),
            FieldDef::char("model"),
            FieldDef::char("relation"),
        ],
    );
    ir_model_fields
        .methods
        .insert("get_field_selection".to_string(), Arc::new(MethodChain::from_methods(vec![Method::new("get_field_selection", get_field_selection)])));
    registry.set_model("ir.model.fields", Arc::new(ir_model_fields));
    // ir.model.fields.selection
    registry.set_model(
        "ir.model.fields.selection",
        Arc::new(stub_class("ir.model.fields.selection", vec![FieldDef::char("value")])),
    );

    // res.partner: the target model of the stub actions, with the `exists`
    // stub the reference conversions call
    let readonly = readonly_sensible_fields;
    let mut partner = stub_class(
        "res.partner",
        vec![
            FieldDef::char("display_name"),
            FieldDef::char("partner_id").readonly(readonly),
            FieldDef::char("user_id").readonly(readonly),
            FieldDef::char("user_ids").readonly(readonly),
            FieldDef::char("stage_id").readonly(readonly),
            FieldDef::char("state").readonly(readonly),
            FieldDef::char("active").readonly(readonly),
        ],
    );
    partner.methods.insert(
        "exists".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new("exists", stub_exists)])),
    );
    registry.set_model("res.partner", Arc::new(partner));

    // ir.default: the defaults lookup of `default_get` (no defaults)
    let mut ir_default = stub_class("ir.default", Vec::new());
    ir_default.methods.insert(
        "_get_model_defaults".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_get_model_defaults", _get_model_defaults)])),
    );
    registry.set_model("ir.default", Arc::new(ir_default));

    registry
}

/// An `Environment` over the fixture registry.
pub(crate) fn server_env(readonly_sensible_fields: bool) -> Environment {
    Environment::detached(Arc::new(registry_with(readonly_sensible_fields)))
}

/// A `ir.actions.server` new record whose fields are primed from `vals`
/// (nothing touches the database: the values live in the cache).
pub(crate) async fn primed_action(recs: &Records, vals: Object) -> Records {
    let record = recs.browse(vec![Id::New(NewId::new())]);
    record.update_cache(vals, false).await.expect("priming the server action");
    record
}

/// A stub record of ``model`` with the given database id, primed from `vals`.
pub(crate) async fn primed(env: &Environment, model: &str, id: i64, vals: Object) -> Records {
    let class = env.registry().get_model(model).expect("stub model in the fixture registry");
    let record = Records::new(env.clone(), class, vec![Id::Db(id)]);
    record.update_cache(vals, false).await.expect("priming the stub record");
    record
}

/// Prime the stub comodel records the tests read.
pub(crate) async fn prime_stubs(env: &Environment) {
    let mut partner_model = Object::new();
    partner_model.insert("id".to_string(), Value::Int(PARTNER_MODEL_ID));
    partner_model.insert("model".to_string(), v!("res.partner"));
    partner_model.insert("name".to_string(), v!("Contact"));
    primed(env, "ir.model", PARTNER_MODEL_ID, partner_model).await;

    let stubs = [
        field_stub(CHAR_FIELD_ID, "x_name", "char"),
        field_stub(BOOLEAN_FIELD_ID, "x_active", "boolean"),
        field_stub(M2O_FIELD_ID, "x_parent_id", "many2one"),
        field_stub(FLOAT_FIELD_ID, "x_latitude", "float"),
        field_stub(HTML_FIELD_ID, "x_comment", "html"),
        field_stub(M2M_FIELD_ID, "x_category_id", "many2many"),
    ];
    for (id, vals) in stubs {
        primed(env, "ir.model.fields", id, vals).await;
    }

    let mut selection_value = Object::new();
    selection_value.insert("id".to_string(), Value::Int(SELECTION_VALUE_ID));
    selection_value.insert("value".to_string(), v!("after"));
    primed(env, "ir.model.fields.selection", SELECTION_VALUE_ID, selection_value).await;

    let mut partner = Object::new();
    partner.insert("id".to_string(), Value::Int(7));
    partner.insert("display_name".to_string(), v!("TestingPartner"));
    primed(env, "res.partner", 7, partner).await;
}

/// The fixture environment with its stub records primed; pass `true` to make
/// the sensible default fields of the `res.partner` stub readonly.
pub(crate) async fn primed_env(readonly_sensible_fields: bool) -> Environment {
    let env = server_env(readonly_sensible_fields);
    prime_stubs(&env).await;
    env
}

/// The empty `ir.actions.server` recordset over a fixture environment whose
/// stub records are primed (what the async tests use).
pub(crate) async fn primed_server_recs() -> (Environment, Records) {
    let env = primed_env(false).await;
    let class = env.registry().get_model("ir.actions.server").unwrap();
    (env.clone(), Records::new(env, class, ()))
}
