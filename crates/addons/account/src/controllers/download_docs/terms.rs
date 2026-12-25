//! Port of `odoo/addons/account/controllers/terms.py` (unit
//! account-ctl-download_docs).

#![allow(unreachable_code)]

use std::sync::Arc;

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Handler, Readonly, Route, RouteArgs, RouteType};
use odoo_orm::environments::Environment;

use super::{call_value, merged_params, render_template};

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `sitemap_terms(env, rule, qs)`: the sitemap entry of `/terms` — served
/// only when the invoice terms are enabled and rendered as HTML. A Python
/// generator yields at most one entry; the port collects it into a list.
pub async fn sitemap_terms(
    env: &Environment,
    rule: &Value,
    qs: Option<&str>,
) -> OdooResult<Vec<Object>> {
    let _ = rule;
    // if qs and qs.lower() not in '/terms': return
    if let Some(qs) = qs.filter(|qs| !qs.is_empty()) {
        if !"/terms".contains(&qs.to_lowercase()) {
            return Ok(Vec::new());
        }
    }
    // use_invoice_terms = env['ir.config_parameter'].sudo().get_bool('account.use_invoice_terms')
    let use_invoice_terms = call_value(
        env.model("ir.config_parameter")
            .sudo(true)
            .call("get_bool", &[v!("account.use_invoice_terms")], &Object::new())
            .await?,
    )
    .is_truthy();
    // if use_invoice_terms and env.company.terms_type == 'html':
    //     yield {'loc': '/terms'}
    if use_invoice_terms && env.company().await?.get("terms_type").await?.py_eq(&v!("html")) {
        return Ok(vec![vals! {"loc": "/terms"}]);
    }
    Ok(Vec::new())
}

/// `terms_conditions(**kwargs)` — `/terms` (`type='http'`, `auth='public'`,
/// `website=True`, `sitemap=sitemap_terms`): the invoice terms page of the
/// company, or the `http_routing.http_error` page when the terms are not
/// published.
async fn terms_conditions(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let _ = merged_params(&args); // **kwargs: unused
    let env = req.env()?;
    // use_invoice_terms = request.env['ir.config_parameter'].sudo().get_bool(
    //     'account.use_invoice_terms')
    let use_invoice_terms = call_value(
        env.model("ir.config_parameter")
            .sudo(true)
            .call("get_bool", &[v!("account.use_invoice_terms")], &Object::new())
            .await?,
    )
    .is_truthy();
    // if not (use_invoice_terms and request.env.company.terms_type == 'html'):
    //     return request.render('http_routing.http_error', {...})
    if !(use_invoice_terms && env.company().await?.get("terms_type").await?.py_eq(&v!("html"))) {
        return render_template(
            "http_routing.http_error",
            Some(vals! {
                "status_code": "Oops",
                "status_message": "The requested page is invalid, or doesn't exist anymore.",
            }),
        );
    }
    let values = vals! {
        "use_invoice_terms": use_invoice_terms,
        // 'company': request.env.company — a recordset cannot travel in the
        // rendering values (contract §14): the ids travel, like in the RPC shape
        "company": super::ids_value(&env.company().await?),
    };
    // return request.render("account.account_terms_conditions_page", values)
    render_template("account.account_terms_conditions_page", Some(values))
}

/// The routes of `terms.py`, in declaration order. The `sitemap` kwarg of the
/// decorator travels in `routing` as the marker `"sitemap_terms"` (the sitemap
/// generation reads it; the ported generator is [`sitemap_terms`]).
pub fn defs() -> Vec<Route> {
    vec![
        // @http.route('/terms', type='http', auth='public', website=True, sitemap=sitemap_terms)
        Route {
            path: "/terms",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true, "sitemap": "sitemap_terms"},
            handler: http_handler!(terms_conditions),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::method::{Method, Params, Ret};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    // `ir.config_parameter.get_bool` of the fixture (positional key).
    odoo_orm::method! {
        async fn get_bool(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let key: String = p.get("key", String::new())?;
            p.done()?;
            Ok(Ret::Value(Value::Bool(key == "account.use_invoice_terms")))
        }
    }

    fn method(name: &'static str, func: odoo_orm::method::MethodFn) -> Arc<MethodChain> {
        Arc::new(MethodChain::from_methods(vec![Method::new(name, func)]))
    }

    /// An environment with `ir.config_parameter` (`get_bool`), `res.users`
    /// (`company_id`) and `res.company` (`terms_type`, cached on the fixture
    /// company).
    async fn env(terms_type: &str) -> Environment {
        let mut registry = Registry::init("terms_test_db", Vec::new());
        let mut parameter = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        parameter.fields.insert("id".into(), FieldDef::id());
        parameter.methods.insert("get_bool".into(), method("get_bool", get_bool));
        registry.set_model("ir.config_parameter", Arc::new(parameter));
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        let mut company_id = FieldDef::many2one("company_id", "res.company");
        company_id.setup_attrs("res.users", "company_id");
        users.fields.insert("company_id".into(), company_id);
        registry.set_model("res.users", Arc::new(users));
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), FieldDef::id());
        let mut terms = FieldDef::char("terms_type");
        terms.setup_attrs("res.company", "terms_type");
        company.fields.insert("terms_type".into(), terms);
        registry.set_model("res.company", Arc::new(company));
        let env = Environment::detached(Arc::new(registry));
        // cache the user's company (the detached cursor cannot fetch it), then
        // the terms_type of that company
        let user = env.user();
        let field = user.class().get_field("company_id").unwrap().clone();
        env.cache().set(&user, &field, Value::Int(1), false).await.unwrap();
        let company = env.company().await.unwrap();
        let field = company.class().get_field("terms_type").unwrap().clone();
        env.cache().set(&company, &field, Value::from(terms_type), false).await.unwrap();
        env
    }

    /// `sitemap_terms`: the entry only when the terms are enabled and HTML;
    /// a `qs` outside `/terms` filters the entry out.
    #[tokio::test]
    async fn test_sitemap_terms() {
        {
            let env = env("html").await;

            // enabled + html, no qs: the entry
            let entries = sitemap_terms(&env, &Value::Bool(false), None).await.unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].get("loc").and_then(Value::as_str), Some("/terms"));

            // a qs that is not a piece of '/terms' filters the entry
            let entries = sitemap_terms(&env, &Value::Bool(false), Some("/terms?x=1")).await.unwrap();
            assert!(entries.is_empty());

            // a qs that is a piece of '/terms' keeps it
            let entries = sitemap_terms(&env, &Value::Bool(false), Some("/TER")).await.unwrap();
            assert_eq!(entries.len(), 1, "{entries:?}");
        }

        // plain terms: no entry
        let env = env("plain").await;
        let entries = sitemap_terms(&env, &Value::Bool(false), None).await.unwrap();
        assert!(entries.is_empty());
    }

    /// The route of `defs()` against the `@route` decorator.
    #[test]
    fn test_defs() {
        let routes = defs();
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].path, "/terms");
        assert_eq!(routes[0].type_, RouteType::Http);
        assert_eq!(routes[0].auth, Auth::Public);
        let Readonly::Fixed(readonly) = routes[0].readonly else {
            panic!("readonly must be a fixed flag");
        };
        assert!(!readonly);
        assert!(routes[0].routing.get("website").map(Value::is_truthy).unwrap_or(false));
        assert_eq!(routes[0].routing.get("sitemap").and_then(Value::as_str), Some("sitemap_terms"));
    }
}
