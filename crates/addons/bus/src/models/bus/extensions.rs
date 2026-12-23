//! Port of `odoo/addons/bus/models: ir_attachment.py (11), ir_http.py (28),
//! ir_model.py (36), ir_qweb.py (11)` — the `_inherit` extensions of the bus
//! addon over the base models (submodule of `bus.rs`, unit bus-mdl-bus).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldArgs;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::ret_value;

// ---------------------------------------------------------------------------
// IrAttachment (ir_attachment.py:6-11)
// ---------------------------------------------------------------------------

/// `class IrAttachment(models.Model)` (ir_attachment.py:6) —
/// `_name = _inherit = ["ir.attachment", "bus.listener.mixin"]`.
pub struct IrAttachment;

impl ModelDef for IrAttachment {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta { inherit: vec!["ir.attachment".into(), "bus.listener.mixin".into()], ..ModelMeta::new("ir.attachment") }
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_bus_channels", _bus_channels)]
    }
}

method! {
    /// `_bus_channels()` (ir_attachment.py:10).
    async fn _bus_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.env().user().call("_bus_channels", &[], &Object::new()).await
    }
}

// ---------------------------------------------------------------------------
// IrHttp (ir_http.py:7-28)
// ---------------------------------------------------------------------------

/// `class IrHttp(models.AbstractModel)` (ir_http.py:7) — the pure
/// `_inherit = "ir.http"` extension.
pub struct IrHttp;

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.http"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_bus_session_info", _get_bus_session_info),
            // @api.model
            Method::new("get_frontend_session_info", get_frontend_session_info).model(),
            Method::new("session_info", session_info),
        ]
    }
}

/// `WebsocketConnectionHandler._VERSION` (bus/websocket.py, unit
/// bus-tls-websocket).
fn websocket_connection_handler_version() -> OdooResult<Value> {
    todo!("TODO(port): ir_http.py:14 uses bus.websocket.WebsocketConnectionHandler._VERSION (unit bus-tls-websocket)")
}

method! {
    /// `_get_bus_session_info(with_last_id=True)` (ir_http.py:10).
    async fn _get_bus_session_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let with_last_id: bool = p.get("with_last_id", true)?;
        p.done()?;
        let last_id = if with_last_id {
            // sudo - bus.bus: reading the last bus id isn't sensitive.
            ret_value(
                recs.model("bus.bus").sudo(true).call("_bus_last_id", &[], &Object::new()).await?,
                "bus.bus._bus_last_id",
            )?
        } else {
            null
        };
        let worker_version = websocket_connection_handler_version()?;
        Ok(Ret::Value(v!({
            "last_id": last_id,
            "worker_version": worker_version,
        })))
    }
}

method! {
    /// `get_frontend_session_info()` (ir_http.py:18).
    async fn get_frontend_session_info(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let session_info = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(Value::Object(session_info)) => session_info,
            _ => return Err(OdooError::internal("ir.http.get_frontend_session_info did not return a dict")),
        };
        // Avoid a query on every frontend page load. Bus service users can fetch last_id
        // when they start using the bus, e.g. livechat on its first chat.
        let bus_info = ret_value(
            recs.call("_get_bus_session_info", &[], &vals! {"with_last_id": false}).await?,
            "ir.http._get_bus_session_info",
        )?;
        let mut session_info = session_info;
        session_info.insert("bus_info".to_string(), bus_info);
        Ok(Ret::Value(Value::Object(session_info)))
    }
}

method! {
    /// `session_info()` (ir_http.py:25).
    async fn session_info(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let session_info = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(Value::Object(session_info)) => session_info,
            _ => return Err(OdooError::internal("ir.http.session_info did not return a dict")),
        };
        let bus_info = ret_value(
            recs.call("_get_bus_session_info", &[], &Object::new()).await?,
            "ir.http._get_bus_session_info",
        )?;
        let mut session_info = session_info;
        session_info.insert("bus_info".to_string(), bus_info);
        Ok(Ret::Value(Value::Object(session_info)))
    }
}

// ---------------------------------------------------------------------------
// IrModel (ir_model.py:6-36)
// ---------------------------------------------------------------------------

/// `class IrModel(models.Model)` (ir_model.py:6) — the pure
/// `_inherit = 'ir.model'` extension.
pub struct IrModel;

impl ModelDef for IrModel {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.model"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_model_definitions", _get_model_definitions)]
    }
}

method! {
    /// `_get_model_definitions(model_names_to_fetch)` (ir_model.py:9).
    async fn _get_model_definitions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_names_to_fetch: Vec<String> = p.get("model_names_to_fetch", Vec::new())?;
        p.done()?;
        let env = recs.env();
        let in_fetch = |name: &str| model_names_to_fetch.iter().any(|other| other == name);
        let mut model_definitions: Object = Object::new();
        for model_name in &model_names_to_fetch {
            // Python: `self.env[model_name]` — a KeyError for an unknown model.
            let model = env.try_model(model_name)?;
            // get fields, relational fields are kept only if the related model is in model_names_to_fetch
            let attributes = Value::from_vec(
                [
                    "name",
                    "type",
                    "relation",
                    "required",
                    "readonly",
                    "selection",
                    "string",
                    "definition_record",
                    "definition_record_field",
                    "model_field",
                ]
                .iter()
                .map(|attribute| Value::from(*attribute))
                .collect::<Vec<Value>>(),
            );
            let fields_data = ret_value(
                model.call("fields_get", &[], &vals! {"attributes": attributes}).await?,
                "fields_get",
            )?;
            let mut fields_data = match fields_data {
                Value::Object(fields) => fields,
                _ => return Err(OdooError::internal("fields_get did not return a dict")),
            };
            fields_data.retain(|_fname, field_data| match field_data.get("relation") {
                Some(relation) if relation.is_truthy() => {
                    relation.as_str().is_some_and(&in_fetch)
                }
                _ => true,
            });
            for (fname, field_data) in fields_data.iter_mut() {
                let Some(field) = model.class().field(fname) else {
                    // Python: `if fname in model._fields`
                    continue;
                };
                // Python: `model.pool.field_inverses[model._fields[fname]]`
                let key = odoo_orm::fields::field_key(model.model_name(), fname);
                let inverses = env.registry().field_inverses()?.get(&key).to_vec();
                let mut inverse_fname_by_model_name: Object = Object::new();
                for inverse_key in inverses {
                    if !in_fetch(&inverse_key.0) {
                        continue;
                    }
                    // Python:
                    // `model.env[field.model_name].has_field_access(field, 'read')`
                    let inverse_model = env.model(&inverse_key.0);
                    let inverse_field = inverse_model.class().get_field(&inverse_key.1)?;
                    if inverse_model.has_field_access(inverse_field, "read").await? {
                        inverse_fname_by_model_name
                            .insert(inverse_key.0.clone(), Value::from(inverse_key.1.clone()));
                    }
                }
                if !inverse_fname_by_model_name.is_empty() {
                    field_data
                        .insert("inverse_fname_by_model_name".to_string(), Value::Object(inverse_fname_by_model_name));
                }
                if field_data.get("type").and_then(Value::as_str) == Some("many2one_reference") {
                    let model_field = match &field.args {
                        FieldArgs::Many2oneReference { model_field: Some(model_field) } => model_field.clone(),
                        _ => String::new(),
                    };
                    field_data.insert("model_name_ref_fname".to_string(), Value::from(model_field));
                }
            }
            model_definitions.insert(model_name.clone(), v!({"fields": fields_data}));
        }
        Ok(Ret::Value(Value::Object(model_definitions)))
    }
}

// ---------------------------------------------------------------------------
// IrQWeb (ir_qweb.py:5-11)
// ---------------------------------------------------------------------------

/// `class IrQWeb(models.AbstractModel)` (ir_qweb.py:5) — the pure
/// `_inherit = "ir.qweb"` extension.
pub struct IrQWeb;

impl ModelDef for IrQWeb {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_bundles_to_pregenarate", _get_bundles_to_pregenarate)]
    }
}

/// `js_assets | assets` — the set union of the Python `_get_bundles_to_pregenarate`.
fn union_with_asset(set: &Value, asset: &str) -> Value {
    let mut items: Vec<Value> = set.as_slice().unwrap_or_default().to_vec();
    if !items.iter().any(|item| item.as_str() == Some(asset)) {
        items.push(Value::from(asset));
    }
    Value::from_vec(items)
}

method! {
    /// `_get_bundles_to_pregenarate()` (ir_qweb.py:8).
    async fn _get_bundles_to_pregenarate(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let result = ret_value(cx.call_super(recs, args, kwargs).await?, "ir.qweb._get_bundles_to_pregenarate")?;
        let Value::Tuple(bundles) = result else {
            return Err(OdooError::internal(
                "ir.qweb._get_bundles_to_pregenarate did not return (js_assets, css_assets, bin_assets)",
            ));
        };
        let assets = "bus.websocket_worker_assets";
        let js_assets = union_with_asset(bundles.first().unwrap_or(&v!([])), assets);
        let css_assets = union_with_asset(bundles.get(1).unwrap_or(&v!([])), assets);
        let bin_assets = bundles.get(2).cloned().unwrap_or_else(|| v!([]));
        Ok(Ret::Value(v!((js_assets, css_assets, bin_assets))))
    }
}
