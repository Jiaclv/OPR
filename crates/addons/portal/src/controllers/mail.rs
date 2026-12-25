//! Port of `odoo/addons/portal/controllers: mail.py (61), message_reaction.py
//! (17), portal.py (1187), thread.py (170), web.py (27)` (unit portal-ctl-mail).
//!
//! One Rust module per Python file under [`mail/`], each exporting its routes
//! through `defs()`; this file concatenates them in the import order of the
//! Python `controllers/__init__.py` (mail.py, message_reaction.py — no
//! routes, portal.py, thread.py — no routes, web.py) and carries the helpers
//! the submodules share.
//!
//! The `werkzeug.urls` primitives the Python files lean on (`url_parse`,
//! `url_decode_query`, `url_encode`, `url_quote`) are ported in the [`urls`]
//! submodule: `odoo_tools::urls` only carries `urljoin`.
//!
//! STATUS: partial — the remaining `todo!()` seams are the other units the
//! controllers call (`portal.utils`, the mail controllers and the
//! `mail.tools.discuss.Store` machinery).

/// Wrap one async handler into the boxed [`odoo_http::routing_map::Handler`]
/// shape of the routing map (docs/HTTP_DESIGN.md §3; the same closure form
/// the `web` controller units use). The macro must be defined before the
/// module declarations below to be in their textual scope.
macro_rules! http_handler {
    ($name:ident) => {{
        let handler: odoo_http::routing_map::Handler = std::sync::Arc::new(
            |req: &odoo_http::requestlib::Request, args: odoo_http::routing_map::RouteArgs| {
                Box::pin(async move { $name(req, args).await })
            },
        );
        handler
    }};
}

#[path = "mail/urls.rs"]
pub mod urls;
#[path = "mail/mail.rs"]
pub mod mail;
#[path = "mail/message_reaction.rs"]
pub mod message_reaction;
#[path = "mail/portal.rs"]
pub mod portal;
#[path = "mail/thread.rs"]
pub mod thread;
#[path = "mail/web.rs"]
pub mod web;

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::Route;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

/// Every route of the unit, in the order of the Python `controllers/__init__.py`
/// (`message_reaction.py` and `thread.py` add no `@route` of their own).
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(mail::defs());
    routes.extend(portal::defs());
    routes.extend(web::defs());
    routes
}

//
// The helpers the controller submodules share.
//

/// What a model call returned (`Ret` -> `Value`): a `None` becomes `null` and
/// a recordset becomes its ids (the RPC serialization convention,
/// docs/ORM_DESIGN.md §5).
pub(crate) fn ret_value(ret: Ret) -> OdooResult<Value> {
    Ok(match ret {
        Ret::None => null,
        Ret::Value(value) => value,
        Ret::Records(records) => {
            Value::from(records.ids().iter().map(Id::to_value).collect::<Vec<_>>())
        }
    })
}

/// What a model call returned when Python expects a dict.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    ret_value(ret)?
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict")))
}

/// The recordset carried by a model-call result (`Records::call` returns a
/// `Ret`; the dynamic `Value` shape cannot hold a recordset).
pub(crate) fn ret_records(ret: Ret) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        Ret::Value(value) => Err(OdooError::internal(format!(
            "expected a recordset from the model call, got {value}"
        ))),
        Ret::None => Err(OdooError::internal(
            "expected a recordset from the model call, got None",
        )),
    }
}

/// `hasattr(recordset, field_name)` for a *field* of the model: the field is
/// registered on the model class (Python reads `self.env[model]._fields`).
pub(crate) fn has_field(recs: &Records, field_name: &str) -> bool {
    recs.env()
        .registry()
        .get_model(recs.model_name())
        .map(|class| class.fields.contains_key(field_name))
        .unwrap_or(false)
}

/// `hasattr(recordset, name)` for a *method* of the model (Python reads
/// `getattr` on the registry class, e.g. the `phone_validation` guard).
pub(crate) fn has_method(recs: &Records, name: &str) -> bool {
    recs.env()
        .registry()
        .get_model(recs.model_name())
        .map(|class| class.methods.contains_key(name))
        .unwrap_or(false)
}

/// `field._description_string(env)`: the label of a field — its `string`, or
/// the capitalized field name (fields.py `_description_string`; the
/// underscore-separated name becomes spaces, like the Python name guess).
pub(crate) fn field_description_string(field: &odoo_orm::fields::FieldDef) -> String {
    match &field.string {
        Some(string) => string.clone(),
        None => {
            let name = field.name.replace('_', " ");
            let mut chars = name.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

/// A required argument of a handler (Python: the missing parameter of the
/// method binding is a `TypeError`).
pub(crate) fn required_kw<'a>(params: &'a Object, name: &str, fname: &str) -> OdooResult<&'a Value> {
    params.get(name).ok_or_else(|| {
        OdooError::internal(format!("{fname}() missing 1 required positional argument: '{name}'"))
    })
}

/// `request.render(template, qcontext, lazy=True)`: the render of the
/// controllers that answer with a template page.
///
/// Python builds a lazy `Response(template=..., qcontext=...)` whose
/// `flatten()` (base `_dispatch`, ir_http.py:484) renders through
/// `request.env['ir.ui.view']._render_template(self.template, self.qcontext)`.
/// The port renders eagerly here, because `Response::render`'s future is not
/// `Send` (http-core's `Response::render` holds `&Response` across its await
/// while `ResponseBody` carries an axum body that is `!Sync`), so a `Handler`
/// future cannot call it; the rendered markup becomes the response body.
pub(crate) async fn render_template(
    req: &Request,
    template: &str,
    qcontext: Option<Object>,
) -> OdooResult<Response> {
    let env = req.env()?;
    let values = Value::Object(qcontext.unwrap_or_default());
    let rendered = match env
        .model("ir.ui.view")
        .call("_render_template", &[v!(template), values], &Object::new())
        .await?
    {
        Ret::Value(value) => value.to_string(),
        Ret::None => String::new(),
        _ => return Err(OdooError::internal("_render_template did not return a string")),
    };
    Ok(Response::new(rendered))
}

/// `int(request_param)` on a query/form value: `None` stays `None`, a digit
/// string parses, anything else is the Python `ValueError`.
pub(crate) fn int_or_none(value: &Value) -> OdooResult<Option<i64>> {
    if value.is_null() || *value == Value::Bool(false) {
        return Ok(None);
    }
    match value {
        Value::Int(id) => Ok(Some(*id)),
        Value::Str(text) => {
            if text.is_empty() {
                // Python: `int('')` raises; the callers pass `partner_id and
                // int(partner_id)` so an empty string never reaches it.
                return Err(OdooError::internal(
                    "invalid literal for int() with base 10: ''",
                ));
            }
            text.parse::<i64>().map(Some).map_err(|_| {
                OdooError::internal(format!(
                    "invalid literal for int() with base 10: '{text}'"
                ))
            })
        }
        other => Err(OdooError::internal(format!(
            "int() argument must be a string or a number, not '{:?}'",
            other.type_name(),
        ))),
    }
}

/// `str.isdigit()` on a value rendered as Python `str()` (pager's `page`).
pub(crate) fn value_isdigit(value: &Value) -> bool {
    let text = value.to_string();
    !text.is_empty() && text.chars().all(|c| c.is_numeric())
}
