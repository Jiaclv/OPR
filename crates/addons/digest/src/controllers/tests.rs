//! Tests of the `portal.py` controller port (unit digest-ctl-portal): the
//! route table against the Python decorators, and the control flow of the two
//! cores on a database-less environment (the token branch needs PostgreSQL for
//! `exists()` and is listed in the status file).

use std::sync::Arc;

use odoo::init::SUPERUSER_ID;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::method::{BoxedMethod, MethodFn};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::registry::Registry;

use super::*;

// ---------------------------------------------------------------------------
// The route table
// ---------------------------------------------------------------------------

#[test]
fn routes_match_the_python_decorators() {
    let routes = defs();
    assert_eq!(routes.len(), 3);

    // @route('/digest/<int:digest_id>/unsubscribe_oneclik', type='http', website=True,
    //        auth='public', methods=['POST'], csrf=False)
    assert_eq!(routes[0].path, "/digest/<int:digest_id>/unsubscribe_oneclik");
    assert_eq!(routes[0].methods, &["POST"]);
    assert!(matches!(routes[0].type_, RouteType::Http));
    assert!(matches!(routes[0].auth, Auth::Public));
    assert_eq!(routes[0].csrf, Some(false));
    assert!(matches!(routes[0].readonly, Readonly::Fixed(false)));
    assert_eq!(routes[0].routing.get("website"), Some(&v!(true)));

    // @route('/digest/<int:digest_id>/unsubscribe', type='http', website=True,
    //        auth='public', methods=['GET', 'POST'])
    assert_eq!(routes[1].path, "/digest/<int:digest_id>/unsubscribe");
    assert_eq!(routes[1].methods, &["GET", "POST"]);
    assert!(matches!(routes[1].type_, RouteType::Http));
    assert!(matches!(routes[1].auth, Auth::Public));
    // not set on the decorator: the per-type default carries no override
    assert_eq!(routes[1].csrf, None);
    assert_eq!(routes[1].routing.get("website"), Some(&v!(true)));

    // @route('/digest/<int:digest_id>/set_periodicity', type='http', website=True,
    //        auth='user')
    assert_eq!(routes[2].path, "/digest/<int:digest_id>/set_periodicity");
    assert_eq!(routes[2].methods, &[] as &[&str]);
    assert!(matches!(routes[2].type_, RouteType::Http));
    assert!(matches!(routes[2].auth, Auth::User));
    assert_eq!(routes[2].routing.get("website"), Some(&v!(true)));
}

// ---------------------------------------------------------------------------
// The one-click guard (portal.py:41)
// ---------------------------------------------------------------------------

#[test]
fn one_click_guard() {
    // `one_click` not given: never forbidden
    assert!(!one_click_is_forbidden(None, false).unwrap());
    assert!(!one_click_is_forbidden(None, true).unwrap());
    // a falsy value (the deprecated form in a header of a GET) passes
    assert!(!one_click_is_forbidden(Some(""), false).unwrap());
    assert!(!one_click_is_forbidden(Some("0"), false).unwrap());
    // rfc8058 one-click: only POST is allowed
    assert!(one_click_is_forbidden(Some("1"), false).unwrap());
    assert!(!one_click_is_forbidden(Some("1"), true).unwrap());
    // `int(one_click)` on a non-number raises ValueError (an internal error)
    let err = one_click_is_forbidden(Some("abc"), false).unwrap_err();
    assert!(err.to_string().contains("invalid literal for int()"), "{err}");
}

// ---------------------------------------------------------------------------
// The cores on a null-cursor environment
// ---------------------------------------------------------------------------

/// The `res.users.has_group` stand-ins of the fixture (fn pointers — the
/// stubs cannot capture the fixture flag).
fn has_group_true<'a>(
    _recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> BoxedMethod<'a> {
    Box::pin(async move { Ok(Ret::Value(v!(true))) })
}

fn has_group_false<'a>(
    _recs: &'a Records,
    _args: &'a [Value],
    _kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> BoxedMethod<'a> {
    Box::pin(async move { Ok(Ret::Value(v!(false))) })
}

/// The `digest.digest.action_set_periodicity` stand-in (the real method is
/// another unit; an empty recordset is a no-op).
fn action_set_periodicity<'a>(
    recs: &'a Records,
    args: &'a [Value],
    kwargs: &'a Object,
    _cx: &'a mut MethodCtx,
) -> BoxedMethod<'a> {
    Box::pin(async move {
        let mut p = Params::new(args, kwargs);
        let periodicity: String = p.get("periodicity", String::new())?;
        p.done()?;
        recs.set("periodicity", Value::from(periodicity)).await?;
        Ok(Ret::None)
    })
}

/// A `res.users` stand-in for the group check, and an empty `digest.digest`.
fn fixture(admin: bool) -> Environment {
    let mut registry = Registry::init("digest_portal_test_db", Vec::new());
    let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
    users.fields.insert("id".into(), FieldDef::id());
    let mut share = FieldDef::boolean("share");
    share.setup_attrs("res.users", "share");
    users.fields.insert("share".into(), share);
    let stub: MethodFn = if admin { has_group_true } else { has_group_false };
    users.methods.insert(
        "has_group".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("has_group", stub)])),
    );
    registry.set_model("res.users", Arc::new(users));
    let mut digests = ModelClass::new("digest.digest", ModelMeta::new("digest.digest"));
    digests.fields.insert("id".into(), FieldDef::id());
    let mut periodicity = FieldDef::selection(
        "periodicity",
        odoo_orm::fields::SelectionSpec::Static(vec![
            ("daily".to_string(), "Daily".to_string()),
            ("weekly".to_string(), "Weekly".to_string()),
            ("monthly".to_string(), "Monthly".to_string()),
            ("quarterly".to_string(), "Quarterly".to_string()),
        ]),
    );
    periodicity.setup_attrs("digest.digest", "periodicity");
    digests.fields.insert("periodicity".into(), periodicity);
    digests.methods.insert(
        "action_set_periodicity".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new(
            "action_set_periodicity",
            action_set_periodicity,
        )])),
    );
    registry.set_model("digest.digest", Arc::new(digests));
    Environment::new(
        Cursor::null("digest_portal_test_db"),
        SUPERUSER_ID,
        Object::new(),
        true,
        Arc::new(registry),
    )
    .expect("null-cursor environment")
}

#[tokio::test]
async fn unsubscribe_without_token_on_an_unknown_digest_is_not_found() {
    let env = fixture(true);
    // digest_sudo = browse(1).exists() — no rows on the null cursor, so the
    // final `else` of the Python raises NotFound (the port: MissingError 404).
    let err = unsubscribe_core(env, 1, None, None, None, false).await.unwrap_err();
    assert_eq!(err.http_status(), 404, "{err}");
}

#[tokio::test]
async fn set_periodicity_requires_the_erp_manager_group() {
    let env = fixture(false);
    // `if not request.env.user.has_group('base.group_erp_manager'): raise Forbidden()`
    let err = set_periodicity_core(env, 1, "weekly").await.unwrap_err();
    assert_eq!(err.http_status(), 403, "{err}");
    assert!(err.to_string().contains("Forbidden"), "{err}");
}

#[tokio::test]
async fn set_periodicity_rejects_an_invalid_periodicity() {
    let env = fixture(true);
    // `if periodicity not in ('daily', 'weekly', 'monthly', 'quarterly'): raise ValueError(...)`
    let err = set_periodicity_core(env, 1, "nope").await.unwrap_err();
    assert!(err.to_string().contains("Invalid periodicity set on digest"), "{err}");
}

#[tokio::test]
async fn set_periodicity_applies_on_the_digest() {
    let env = fixture(true);
    // browse(1).exists() is empty on the null cursor: the control flow runs
    // and the (no-op on an empty recordset) action is called.
    let digest = set_periodicity_core(env, 1, "weekly").await.unwrap();
    assert!(digest.is_empty());
}
