//! Port of `odoo/addons/web/controllers/view.py` (unit web-ctl-dataset).
//!
//! The `View` controller: `/web/view/edit_custom`, the custom-view editor of
//! the web client.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_orm::identifiers::Id;

use super::{jsonrpc_result, merged_params, required_kw};

/// The routes of `view.py`, in declaration order.
pub fn defs() -> Vec<Route> {
    vec![
        // View.edit_custom
        Route {
            path: "/web/view/edit_custom",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(edit_custom),
        },
    ]
}

/// `edit_custom(custom_id, arch)`: edit a custom view.
///
/// :param int custom_id: the id of the edited custom view
/// :param str arch: the edited arch of the custom view
/// :returns: dict with acknowledged operation (result set to True)
async fn edit_custom(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let custom_id = required_kw(&params, "custom_id", "edit_custom")?.clone();
    let arch = required_kw(&params, "arch", "edit_custom")?.clone();

    let env = req.env()?;
    let custom_view = env
        .model("ir.ui.view.custom")
        .sudo(true)
        .browse(vec![Id::from_value(&custom_id)?]);

    // Python: `if not custom_view.user_id == request.env.user:` — the m2o
    // field carries the id of the owner; `request.env.user` is the recordset
    // of the current user, compared by id like Python does.
    let owner = custom_view.get("user_id").await?;
    let current_user = env.user();
    let current_user_id = current_user.id()?;
    if !owner.py_eq(&current_user_id.to_value()) {
        // Python: AccessError(_("Custom view %(view)s does not belong to user
        //     %(user)s", view=custom_id, user=self.env.user.login))
        let login = current_user.get("login").await?.to_string();
        return Err(OdooError::access(format!(
            "Custom view {} does not belong to user {}",
            custom_id.to_string(),
            login,
        )));
    }

    // Python: `custom_view.write({'arch': arch})`
    custom_view
        .call("write", &[v!({"arch": arch})], &Object::new())
        .await?;
    jsonrpc_result(req, &v!({"result": true}))
}
