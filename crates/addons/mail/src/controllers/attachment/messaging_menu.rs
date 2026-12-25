//! Port of `odoo/addons/mail/controllers/messaging_menu.py` (unit
//! mail-ctl-attachment): `class MessagingMenuController(WebclientController)`
//! — the messaging-menu tab domains and the two `@store_handler` fetch
//! methods.
//!
//! The Python class extends `WebclientController` (webclient.py, unit
//! mail-ctl-thread): `_resolve_messages` is a call seam, and the store
//! handlers register through the ported `tools/store_handler` registry (see
//! the status file for the registration seam).

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;

use crate::tools::discuss::fields::{AttrValue, FieldFn, Fields, FieldList};
use crate::tools::discuss::Store;

/// `MessagingMenuController._get_menu_tab_domain(self, tab_id)`
/// (messaging_menu.py:14): resolve a messaging menu tab id to its base ORM
/// domain, restricting which records belong to it. `Domain.FALSE` if
/// `tab_id` is unknown to this controller. This domain is used both for
/// lazy-loading and to fetch the tab counter.
pub async fn _get_menu_tab_domain(env: &Environment, tab_id: &str) -> OdooResult<Domain> {
    let partner_id = env.user().get("partner_id").await?.to_i64().unwrap_or_default();
    match tab_id {
        "bookmark" => Ok(Domain::leaf(&v!("bookmarked_partner_ids"), &v!("="), &v!(partner_id))?),
        "notification" => {
            Ok(Domain::leaf(&v!("notification_ids.res_partner_id"), &v!("="), &v!(partner_id))?)
        }
        _ => Ok(Domain::false_()),
    }
}

/// `MessagingMenuController._get_menu_tab_filter_domain(self, tab_id,
/// filter_id)` (messaging_menu.py:28): extra domain ANDed onto `tab_id`'s
/// base domain when `filter_id` is active.
pub async fn _get_menu_tab_filter_domain(_env: &Environment, tab_id: &str, filter_id: &str) -> OdooResult<Domain> {
    if tab_id == "notification" && filter_id == "notification_unread" {
        return Ok(Domain::leaf(&v!("needaction"), &v!("="), &v!(true))?);
    }
    Ok(Domain::false_())
}

/// `MessagingMenuController._get_menu_tab_full_domain(self, tab_id,
/// filter_ids=())` (messaging_menu.py:34): `tab_id`'s domain, ANDed with the
/// domain of each id in `filter_ids`.
///
/// :raise BadRequest: if `tab_id` or any of `filter_ids` don't resolve to a
///     known tab/filter.
pub async fn _get_menu_tab_full_domain(env: &Environment, tab_id: &str, filter_ids: &[Value]) -> OdooResult<Domain> {
    let mut domain = _get_menu_tab_domain(env, tab_id).await?;
    if domain.is_false() {
        // raise BadRequest(self.env._("Unknown messaging menu tab %(tab_id)s", ...))
        return Err(bad_request(format!("Unknown messaging menu tab {tab_id}")));
    }
    for filter_id in filter_ids {
        let filter_id = filter_id.as_str().unwrap_or_default();
        let filter_domain = _get_menu_tab_filter_domain(env, tab_id, filter_id).await?;
        if filter_domain.is_false() {
            // err = self.env._("Unknown messaging menu filter %(filter_id)s for tab %(tab_id)s", ...)
            return Err(bad_request(format!(
                "Unknown messaging menu filter {filter_id} for tab {tab_id}"
            )));
        }
        domain = domain & filter_domain;
    }
    Ok(domain)
}

/// The werkzeug `BadRequest` of the Python: the port's error taxonomy has no
/// 400 variant (`facade::abort(400)` is a `todo!` of the http port), so the
/// status is carried in the message (see the status file, Deviations).
fn bad_request(description: String) -> OdooError {
    OdooError::internal(format!("400 Bad Request: {description}"))
}

/// `MessagingMenuController.store_messaging_menu_initialize_counters(self,
/// store, filter_id_by_tab_id_by_record_type)` (messaging_menu.py:56)
/// (`@store_handler("/mail/messaging_menu/initialize_counters",
/// audience="everyone")`).
pub async fn store_messaging_menu_initialize_counters(
    env: &Environment,
    store: &Store,
    filter_id_by_tab_id_by_record_type: &Value,
) -> OdooResult<()> {
    let filter_id_by_tab_id = filter_id_by_tab_id_by_record_type.get("mail.message");
    if !filter_id_by_tab_id.is_some_and(|value| value.is_truthy()) {
        return Ok(());
    }
    let filter_id_by_tab_id = filter_id_by_tab_id.expect("checked above");
    let domain_by_tab_id = get_menu_counter_domain_by_tab_id(env, &filter_id_by_tab_id).await?;
    // One search per tab: ORing the tab domains prevents the use of their indexes.
    for (tab_id, domain) in &domain_by_tab_id {
        let ids = env
            .model("mail.message")
            .search(&Value::from_vec(domain.iter_legacy()), 0, None, None)
            .await?
            .ids()
            .iter()
            .map(Id::to_value)
            .collect::<Vec<_>>();
        let mut values = Object::new();
        values.insert("init_counter_ids".into(), Value::from_vec(ids));
        let mut id_data = Object::new();
        id_data.insert("id".into(), Value::from(tab_id));
        store
            .add_model_values("MessagingMenuTab", Fields::Dict(values), Some(id_data), false)
            .await?;
    }
    Ok(())
}

/// `MessagingMenuController.get_menu_counter_domain_by_tab_id(self,
/// filter_id_by_tab_id)` (messaging_menu.py:73): resolve the map of tab id
/// to its full domain (taking `tab_id` and `filter_id` into account).
/// The Python dict keeps its insertion order; the port returns the pairs in
/// the same order.
pub async fn get_menu_counter_domain_by_tab_id(
    env: &Environment,
    filter_id_by_tab_id: &Value,
) -> OdooResult<Vec<(String, Domain)>> {
    let empty = Object::new();
    let mapping = filter_id_by_tab_id.as_object().unwrap_or(&empty);
    let mut domains = Vec::with_capacity(mapping.len());
    for (tab_id, filter_id) in mapping {
        // `[filter_id] if filter_id else ()`
        let filter_ids =
            if filter_id.is_truthy() { vec![filter_id.clone()] } else { Vec::new() };
        let domain = _get_menu_tab_full_domain(env, tab_id, &filter_ids).await?;
        domains.push((tab_id.clone(), domain));
    }
    Ok(domains)
}

/// `MessagingMenuController._add_menu_tab_counters_to_store(self, store,
/// candidate_records, domain_by_tab_id)` (messaging_menu.py:82): store each
/// tab's `init_counter_ids`, taken from `candidate_records` filtered on its
/// counter domain.
pub async fn _add_menu_tab_counters_to_store(
    store: &Store,
    candidate_records: &Records,
    domain_by_tab_id: &[(String, Domain)],
) -> OdooResult<()> {
    for (tab_id, domain) in domain_by_tab_id {
        let ids = candidate_records
            .filtered_domain(domain)
            .await?
            .ids()
            .iter()
            .map(Id::to_value)
            .collect::<Vec<_>>();
        let mut values = Object::new();
        values.insert("init_counter_ids".into(), Value::from_vec(ids));
        let mut id_data = Object::new();
        id_data.insert("id".into(), Value::from(tab_id));
        store
            .add_model_values("MessagingMenuTab", Fields::Dict(values), Some(id_data), false)
            .await?;
    }
    Ok(())
}

/// `WebclientController._resolve_messages(self, store, *, domain,
/// fetch_params)` — the inherited helper of `webclient.py` (unit
/// mail-ctl-thread), fetching the messages of a data request into the store.
pub async fn _resolve_messages(
    _env: &Environment,
    _store: &Store,
    _domain: Domain,
    _fetch_params: Object,
) -> OdooResult<Records> {
    todo!("TODO(port): messaging_menu.py:103 uses webclient.py:_resolve_messages (unit mail-ctl-thread)")
}

/// `MessagingMenuController.store_messaging_menu_mail_message_load_more(
/// self, store, tab_id, limit, filter_ids=None, exclude_ids=None,
/// search_term=None)` (messaging_menu.py:93)
/// (`@store_handler("/mail/messaging_menu/mail.message/load_more")`).
pub async fn store_messaging_menu_mail_message_load_more(
    req: &Request,
    env: &Environment,
    store: &Store,
    tab_id: &str,
    limit: i64,
    filter_ids: Option<&Value>,
    exclude_ids: Option<&Value>,
    search_term: Option<&Value>,
) -> OdooResult<()> {
    let domain =
        _get_menu_load_more_domain(env, tab_id, filter_ids, exclude_ids).await?;
    let fetch_params = vals! {
        "limit": limit,
        "search_term": search_term.cloned().unwrap_or(Value::Null),
    };
    let messages = _resolve_messages(env, store, domain, fetch_params).await?;
    if !messages.is_empty() {
        // `request.update_context(add_inbox_fields=True)`
        req.update_context(vals! {"add_inbox_fields": true})?;
    }
    // `store.resolve_data_request(
    //     lambda res: res.attr("is_fully_loaded", len(messages) < limit))`
    let fully_loaded = messages.len() < limit as usize;
    let fields = Fields::Fn(FieldFn::new(move |res: &std::sync::Arc<FieldList>| {
        let res = std::sync::Arc::clone(res);
        Box::pin(async move {
            res.attr("is_fully_loaded", AttrValue::Static(Value::Bool(fully_loaded)), None, false, false)
                .await
        }) as std::pin::Pin<Box<dyn std::future::Future<Output = OdooResult<()>> + Send>>
    }));
    store.resolve_data_request(Some(fields), None).await?;
    Ok(())
}

/// `MessagingMenuController._get_menu_load_more_domain(self, tab_id,
/// filter_ids, exclude_ids)` (messaging_menu.py:114): `tab_id`'s (and
/// `filter_ids`'s) domain, excluding `exclude_ids`.
pub async fn _get_menu_load_more_domain(
    env: &Environment,
    tab_id: &str,
    filter_ids: Option<&Value>,
    exclude_ids: Option<&Value>,
) -> OdooResult<Domain> {
    let filter_ids: Vec<Value> = match filter_ids {
        Some(value) if value.is_truthy() => value.as_slice().unwrap_or(&[]).to_vec(),
        _ => Vec::new(),
    };
    let mut domain = _get_menu_tab_full_domain(env, tab_id, &filter_ids).await?;
    if exclude_ids.is_some_and(Value::is_truthy) {
        domain = domain & Domain::leaf(&v!("id"), &v!("not in"), exclude_ids.unwrap())?;
    }
    Ok(domain)
}

/// The `@store_handler` registrations of the class body (messaging_menu.py:55,
/// 92): Python registers through the `StoreHandlerMethod.__set_name__` hook at
/// import; the port keeps the registrations for the integrator to run once at
/// startup, on the registry of `tools/store_handler`:
///
/// ```text
/// registry.add("/mail/messaging_menu/initialize_counters",
///              "store_messaging_menu_initialize_counters",
///              audience="everyone", readonly=True)   # decorator default
/// registry.add("/mail/messaging_menu/mail.message/load_more",
///              "store_messaging_menu_mail_message_load_more",
///              audience="internal", readonly=True)   # decorator default
/// ```
///
/// The unit crate does not compile `tools/store_handler` (the `tools.rs`
/// aggregator belongs to the integrator), so the registration itself is a
/// `todo!` seam (see the status file).
#[allow(dead_code, unused_variables)]
pub fn register_store_handlers() -> OdooResult<()> {
    todo!(
        "TODO(port): messaging_menu.py:55/92 registers the store handlers on \
         mail.tools.store_handler.store_handler_registry (present in the real crate; \
         unit mail-tls-store_handler)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::init::SUPERUSER_ID;
    use odoo::sql_db::Cursor;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::prelude::*;
    use odoo_orm::registry::Registry;
    use std::sync::Arc as StdArc;

    /// A null-cursor environment whose `res.users` carries a `partner_id`
    /// cached value, so the tab domains read `self.env.user.partner_id.id`.
    async fn fixture(partner_id: i64) -> Environment {
        let mut registry = Registry::init("test_db_messaging_menu", Vec::new());
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        let mut partner = FieldDef::many2one("partner_id", "res.partner");
        partner.setup_attrs("res.users", "partner_id");
        users.fields.insert("partner_id".into(), partner);
        registry.set_model("res.users", StdArc::new(users));
        registry.set_model(
            "res.partner",
            StdArc::new(ModelClass::new("res.partner", ModelMeta::new("res.partner"))),
        );
        let env = Environment::new(
            Cursor::null("test_db_messaging_menu"),
            SUPERUSER_ID,
            Object::new(),
            true,
            StdArc::new(registry),
        )
        .expect("null-cursor environment");
        let user = env.user();
        let mut values = Object::new();
        values.insert("partner_id".into(), v!(partner_id));
        user.update_cache(values, false).await.expect("cache seed");
        env
    }

    /// `_get_menu_tab_domain`: the two known tabs and the `Domain.FALSE` of
    /// the unknown ones.
    #[tokio::test]
    async fn menu_tab_domains() {
        let env = fixture(42).await;
        let bookmark = _get_menu_tab_domain(&env, "bookmark").await.unwrap();
        assert!(!bookmark.is_false());
        // `('bookmarked_partner_ids', '=', 42)`
        assert_eq!(
            Value::from_vec(bookmark.iter_legacy()).py_repr(),
            "[['bookmarked_partner_ids', '=', 42]]"
        );
        let notification = _get_menu_tab_domain(&env, "notification").await.unwrap();
        assert_eq!(
            Value::from_vec(notification.iter_legacy()).py_repr(),
            "[['notification_ids.res_partner_id', '=', 42]]"
        );
        assert!(_get_menu_tab_domain(&env, "unknown").await.unwrap().is_false());
    }

    /// `_get_menu_tab_filter_domain`: only
    /// `("notification", "notification_unread")` resolves.
    #[tokio::test]
    async fn menu_tab_filter_domains() {
        let env = fixture(42).await;
        let unread = _get_menu_tab_filter_domain(&env, "notification", "notification_unread")
            .await
            .unwrap();
        assert_eq!(Value::from_vec(unread.iter_legacy()).py_repr(), "[['needaction', '=', True]]");
        assert!(_get_menu_tab_filter_domain(&env, "bookmark", "notification_unread")
            .await
            .unwrap()
            .is_false());
        assert!(_get_menu_tab_filter_domain(&env, "notification", "other")
            .await
            .unwrap()
            .is_false());
    }

    /// `_get_menu_tab_full_domain`: the AND of the tab and the filters, and
    /// the `BadRequest` of the unknown tabs / filters.
    #[tokio::test]
    async fn menu_tab_full_domains() {
        let env = fixture(42).await;
        let domain = _get_menu_tab_full_domain(&env, "notification", &[]).await.unwrap();
        assert_eq!(
            Value::from_vec(domain.iter_legacy()).py_repr(),
            "[['notification_ids.res_partner_id', '=', 42]]"
        );
        let domain = _get_menu_tab_full_domain(&env, "notification", &[v!("notification_unread")])
            .await
            .unwrap();
        assert_eq!(
            Value::from_vec(domain.iter_legacy()).py_repr(),
            "['&', ['notification_ids.res_partner_id', '=', 42], ['needaction', '=', True]]"
        );
        let err = _get_menu_tab_full_domain(&env, "unknown", &[]).await.unwrap_err();
        assert!(err.to_string().contains("Unknown messaging menu tab unknown"), "{err}");
        let err = _get_menu_tab_full_domain(&env, "bookmark", &[v!("notification_unread")])
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("Unknown messaging menu filter notification_unread for tab bookmark"),
            "{err}"
        );
    }

    /// `get_menu_counter_domain_by_tab_id`: one domain per tab, in the dict
    /// order; a falsy filter means no filter at all.
    #[tokio::test]
    async fn counter_domains_by_tab() {
        let env = fixture(42).await;
        let mapping = v!({"bookmark": v!(false), "notification": "notification_unread"});
        let domains = get_menu_counter_domain_by_tab_id(&env, &mapping).await.unwrap();
        assert_eq!(domains.len(), 2);
        assert_eq!(domains[0].0, "bookmark");
        assert!(!domains[0].1.is_false());
        assert_eq!(domains[1].0, "notification");
        assert_eq!(
            Value::from_vec(domains[1].1.iter_legacy()).py_repr(),
            "['&', ['notification_ids.res_partner_id', '=', 42], ['needaction', '=', True]]"
        );
    }

    /// `_get_menu_load_more_domain`: the tab domain minus `exclude_ids`.
    #[tokio::test]
    async fn menu_load_more_domain() {
        let env = fixture(42).await;
        let domain = _get_menu_load_more_domain(&env, "bookmark", None, None).await.unwrap();
        assert_eq!(
            Value::from_vec(domain.iter_legacy()).py_repr(),
            "[['bookmarked_partner_ids', '=', 42]]"
        );
        let domain = _get_menu_load_more_domain(&env, "bookmark", None, Some(&v!([3, 4]))).await.unwrap();
        assert_eq!(
            Value::from_vec(domain.iter_legacy()).py_repr(),
            "['&', ['bookmarked_partner_ids', '=', 42], ['id', 'not in', [3, 4]]]"
        );
        // an unknown tab raises through `_get_menu_tab_full_domain`
        assert!(_get_menu_load_more_domain(&env, "nope", None, None).await.is_err());
    }
}
