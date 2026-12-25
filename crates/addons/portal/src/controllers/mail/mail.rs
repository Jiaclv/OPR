//! Port of `odoo/addons/portal/controllers/mail.py` (unit portal-ctl-mail).
//!
//! The `MailController` override of the mail addon: the two redirect
//! classmethods get the portal fallback (a share user goes to `/my`, and a
//! valid `access_token` of a `portal.mixin` record leads to the front-end
//! view), and `/mail/unfollow` is re-declared with `website=True` so the
//! portal layout serves it.
//!
//! STATUS: the mail addon's controllers (the `super()` targets of the three
//! overrides) are unit `mail-controllers`, not committed yet — the seams are
//! `todo!()`s.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_tools::misc::consteq_str;

use super::{ret_object, urls};

/// `_redirect_to_generic_fallback(model, res_id, access_token=None, **kwargs)`
/// (mail.py:13): the generic fallback of the mail controller is the customer
/// portal for a share user.
///
/// `kwargs` carries the rest of the call (forwarded to the super call).
pub(crate) async fn _redirect_to_generic_fallback(
    req: &Request,
    model: &str,
    res_id: i64,
    access_token: Option<&str>,
    kwargs: &Object,
) -> OdooResult<Response> {
    let _ = (model, res_id, access_token, kwargs);
    // Generic fallback for a share user is the customer portal
    if req.session().uid().is_truthy() && req.env()?.user().get("share").await?.is_truthy() {
        return req.redirect("/my", 303, true).await;
    }
    todo!(
        "TODO(port): mail.py:17 uses mail.controllers.mail.MailController.\
         _redirect_to_generic_fallback (unit mail-controllers)"
    )
}

/// `_redirect_to_record(model, res_id, access_token=None, **kwargs)`
/// (mail.py:20): when the user has no access but provided a valid access
/// token, redirect to the front-end view; `pid` and `hash` are forwarded to
/// the redirect url to authentify the recipient in the chatter.
pub(crate) async fn _redirect_to_record(
    req: &Request,
    model: &str,
    res_id: i64,
    access_token: Option<&Value>,
    kwargs: &Object,
) -> OdooResult<Response> {
    let env = req.env()?;
    // no model / res_id, meaning no possible record -> direct skip to super
    if model.is_empty() || res_id == 0 || !env.contains_model(model) {
        todo!(
            "TODO(port): mail.py:36 uses mail.controllers.mail.MailController.\
             _redirect_to_record (unit mail-controllers)"
        );
    }

    // `isinstance(request.env[model], request.env.registry['portal.mixin'])`:
    // the model is `portal.mixin` or inherits it
    let descendants = env
        .registry()
        .descendants(&["portal.mixin".to_string()], &["inherit"])?;
    let is_portal_mixin = model == "portal.mixin" || descendants.iter().any(|name| name == model);

    if is_portal_mixin {
        // uid = request.session.uid or request.env.ref('base.public_user').id
        let uid = match req.session().uid_opt() {
            Some(uid) => uid,
            None => {
                let public_user = env
                    .ref_("base.public_user", true)
                    .await?
                    .ok_or_else(|| OdooError::internal("base.public_user not found in the database"))?;
                match public_user.id()? {
                    odoo_orm::identifiers::Id::Db(id) => id,
                    odoo_orm::identifiers::Id::New(_) => {
                        return Err(OdooError::internal("base.public_user has no database id"))
                    }
                }
            }
        };
        let record_sudo = env.model(model).sudo(true).browse(res_id).exists().await?;
        // try: record_sudo.with_user(uid).check_access('read')
        let check: OdooResult<()> = record_sudo
            .with_env(env.derived(Some(uid), None, None)?)
            .check_access("read")
            .await;
        // except AccessError:
        if let Err(e) = check {
            if !matches!(e, OdooError::AccessError(_)) {
                return Err(e);
            }
            let stored_token = record_sudo.get("access_token").await?;
            let provided = access_token.and_then(Value::as_str).unwrap_or_default();
            if stored_token.is_truthy()
                && !provided.is_empty()
                && consteq_str(stored_token.as_str().unwrap_or_default(), provided)
            {
                let record_action = ret_object(
                    record_sudo
                        .call("_get_access_action", &[], &vals! {"force_website": true})
                        .await?,
                    "_get_access_action",
                )?;
                if record_action.get("type").and_then(Value::as_str) == Some("ir.actions.act_url") {
                    let pid = kwargs.get("pid").cloned().unwrap_or(null);
                    let hash = kwargs.get("hash").cloned().unwrap_or(null);
                    let url = record_action.get("url").and_then(Value::as_str).unwrap_or_default();
                    if pid.is_truthy() && hash.is_truthy() {
                        let parsed = urls::ParsedUrl::parse(url);
                        let mut url_params = parsed.decode_query();
                        // url_params.update([("pid", pid), ("hash", hash)])
                        url_params.push(("pid".to_string(), pid.to_string()));
                        url_params.push(("hash".to_string(), hash.to_string()));
                        let url =
                            parsed.replace_query(&urls::url_encode_pairs(&url_params, true));
                        return req.redirect(&url, 303, true).await;
                    }
                }
            }
        }
    }
    todo!(
        "TODO(port): mail.py:56 uses mail.controllers.mail.MailController.\
         _redirect_to_record (unit mail-controllers)"
    )
}

/// `mail_action_unfollow(self, model, res_id, pid, token, **kwargs)`
/// (mail.py:60): the same handler as the mail controller, served with the
/// portal layout (`website=True`).
async fn mail_action_unfollow(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let _ = (req, &args);
    todo!(
        "TODO(port): mail.py:61 uses mail.controllers.mail.MailController.\
         mail_action_unfollow (unit mail-controllers)"
    )
}

/// The routes of mail.py, in declaration order. `/mail/unfollow` extends the
/// mail controller's route (`auth='public'`, `csrf=False`) with
/// `website=True`.
pub fn defs() -> Vec<Route> {
    vec![
        // Add website=True to support the portal layout
        // @http.route('/mail/unfollow', type='http', website=True)
        Route {
            path: "/mail/unfollow",
            methods: &[],
            type_: RouteType::Http,
            // inherited from the mail controller's decorator
            auth: Auth::Public,
            csrf: Some(false),
            // the default of the decorator for auth='public'
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(mail_action_unfollow),
        },
    ]
}
