//! Port of `odoo/addons/web/controllers/domain.py` (unit web-ctl-dataset).
//!
//! The `DomainController`: `/web/domain/validate`, the domain validator the
//! web client uses while the user edits a filter.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_orm::domains::Domain;

use super::{jsonrpc_result, merged_params, required_kw, required_string};

/// The routes of `domain.py`, in declaration order.
pub fn defs() -> Vec<Route> {
    vec![
        // DomainController.validate
        Route {
            path: "/web/domain/validate",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(validate),
        },
    ]
}

/// `validate(model, domain)`: parse `domain` and verify that it can be used to
/// search on `model`.
///
/// :return: True when the domain is valid, otherwise False
/// :raises ValidationError: if `model` is invalid
async fn validate(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let model_name = required_string(&params, "model", "validate")?;
    let domain_value = required_kw(&params, "domain", "validate")?.clone();

    let env = req.env()?;
    // Python: `Model = request.env.get(model)` — `None` for an unknown model.
    // (`_model`: the orm snapshot's `validate` takes the placeholder
    // `ModelRef`; the integrator call below passes `&model.sudo(true)` once
    // orm-core lands.)
    let _model = match env.try_model(&model_name) {
        Ok(model) => model,
        // Python: `raise ValidationError(_('Invalid model: %s', model))`
        Err(_) => return Err(OdooError::validation(format!("Invalid model: {model_name}"))),
    };
    // Python: `Domain(domain).validate(Model.sudo())`, then
    // `except (ValueError, TypeError): return False` — those two exception
    // kinds are `OdooError::Internal` here (the domain errors); any other
    // error (access denied, ...) propagates as in Python.
    //
    // NOTE(integrator): the odoo-orm snapshot this unit compiles against still
    // carries the placeholder `query::ModelRef` of orm-domain (unit orm-core
    // replaces it with `&Records`); when it lands, this call becomes
    // `domain.validate(&model.sudo(true)).await` — the `sudo()` of the Python
    // `Model.sudo()` is lost with the placeholder.
    let is_valid = match Domain::new(&domain_value) {
        Ok(domain) => match domain.validate(odoo_orm::query::ModelRef) {
            Ok(()) => true,
            Err(OdooError::Internal(_)) => false,
            Err(err) => return Err(err),
        },
        Err(OdooError::Internal(_)) => false,
        Err(err) => return Err(err),
    };
    jsonrpc_result(req, &Value::Bool(is_valid))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Domain::new` rejects malformed domain lists the way Python's
    /// `Domain(...)` raises `ValueError`; the controller answers `false` for
    /// those instead of failing.
    #[test]
    fn test_domain_new_shapes() {
        // a valid domain list
        assert!(Domain::new(&v!([v!(["name", "=", "abc"])])).is_ok());
        // the `True` / `[]` leaves
        assert!(Domain::new(&v!(true)).is_ok());
        assert!(Domain::new(&v!([])).is_ok());
        // a string is not a domain list (Python ValueError -> Internal)
        assert!(matches!(
            Domain::new(&Value::from("name = abc")),
            Err(OdooError::Internal(_))
        ));
        // a leaf of the wrong arity (Python ValueError -> Internal)
        assert!(matches!(
            Domain::new(&v!([v!(["name", "="])])),
            Err(OdooError::Internal(_))
        ));
    }
}
