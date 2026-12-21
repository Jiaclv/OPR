//! Port of `odoo/addons/web/controllers/model.py` (unit web-ctl-dataset).
//!
//! The `Model` controller: `/web/model/get_definitions`, the field definitions
//! of the models the client asks for.

use odoo::prelude::*;
use odoo_http::requestlib::{json_dumps, Request};
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};

use super::{merged_params, required_string, ret_value};

/// The routes of `model.py`, in declaration order.
pub fn defs() -> Vec<Route> {
    vec![
        // Model.get_model_definitions
        Route {
            path: "/web/model/get_definitions",
            methods: &["POST"],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(get_model_definitions),
        },
    ]
}

/// `get_model_definitions(model_names, **kwargs)`: the field definitions of the
/// given models (`model_names` is a JSON array, sent as a string).
///
/// Python: `request.make_response(dumps(request.env["ir.model"]
///     ._get_definitions(loads(model_names))))` — a `text/html` response whose
/// body is the JSON of the definitions.
async fn get_model_definitions(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let model_names = required_string(&params, "model_names", "get_model_definitions")?;

    // Python: `loads(model_names)` — `json.loads` of the JSON string.
    let parsed = odoo_tools::json::scriptsafe.loads(&model_names)?;

    let env = req.env()?;
    let definitions = ret_value(
        env.model("ir.model")
            .call("_get_definitions", &[parsed], &Object::new())
            .await?,
    );
    // Python: `dumps(...)` (a JSON *string*, i.e. a plain text/html body).
    Ok(Response::new(json_dumps(&definitions)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The body shape of the route: a JSON *string* of the definitions
    /// (`dumps(...)`), like `jsonrpc_result` produces for jsonrpc routes.
    #[test]
    fn test_definition_body_shape() {
        let definitions = v!({"res.partner": v!({"fields": v!({}), "model_fields": v!({})})});
        let body = json_dumps(&definitions);
        // Python's `json.dumps` separates with ', ' and ': '
        assert!(body.contains(r#""res.partner": {"fields": {}"#), "{body}");
    }
}
