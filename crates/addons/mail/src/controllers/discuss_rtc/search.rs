//! Port of `odoo/addons/mail/controllers/discuss/search.py` (unit
//! mail-ctl-discuss_rtc): `class SearchController(http.Controller)` and its
//! single `@mail_route` route.
//!
//! The Python file composes `Domain` objects with `|` / `&`; the port builds
//! the same domains in their legacy list form (the shape the typed `search`
//! wrappers take), the polish-notation `|` / `&` standing for the operators,
//! and parses them back with `Domain::new` for the `_search` call.
//! `model._search(domain, limit=...)` returns a `Query`; Python hands it to
//! `Channel.browse(query)`, the port materializes its ids first
//! (`Query::get_result_ids`) — same records, see the status file.

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::identifiers::Id;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use super::shared::{endpoint_of, make_mail_route, ret_value, store_as_dict};
use crate::tools::discuss::fields::{FieldItem, Fields};
use crate::tools::discuss::Store;

// ---------------------------------------------------------------------------
// The domain leaves of `search` (search.py:15-54) — the Python `Domain` class
// keeps its 3-arguments form; the `|` / `&` operators become the polish
// notation of the legacy list form.
// ---------------------------------------------------------------------------

/// `Domain(field, operator, value)` — the 3-arguments form, as the legacy
/// domain value the typed search wrappers parse (a list of items; here the
/// single leaf).
fn leaf(field: &str, operator: &str, value: Value) -> Value {
    Value::from_vec(vec![Value::from_vec(vec![Value::from(field), Value::from(operator), value])])
}

/// `a | b` — Python's `Domain.__or__` is `['|'] + self + other`.
fn or(a: Value, b: Value) -> Value {
    let mut items = vec![v!("|")];
    items.extend(a.as_slice().unwrap_or_default().iter().cloned());
    items.extend(b.as_slice().unwrap_or_default().iter().cloned());
    Value::from_vec(items)
}

/// `a & b` — Python's `Domain.__and__` is `['&'] + self + other`.
fn and(a: Value, b: Value) -> Value {
    let mut items = vec![v!("&")];
    items.extend(a.as_slice().unwrap_or_default().iter().cloned());
    items.extend(b.as_slice().unwrap_or_default().iter().cloned());
    Value::from_vec(items)
}

/// `readable_own_domain` (search.py:15-19): among the channels of the user,
/// the read rule only restricts the ones of type "channel".
fn readable_own_domain(group_ids: Value) -> Value {
    or(
        or(leaf("channel_type", "!=", v!("channel")), leaf("group_public_id", "=", v!(false))),
        leaf("group_public_id", "in", group_ids),
    )
}

/// `own_domain` (search.py:20): the channels the user is a member of.
/// Python writes `any!` on a `Domain` object (the `!` form only exists on
/// the object); the legacy list form of the same condition is `any`.
fn own_domain() -> Value {
    leaf("channel_member_ids", "any", v!([v!(["is_self", "=", true])]))
}

/// `name_ilike_domain` (search.py:21).
fn name_ilike_domain(term: &Value) -> Value {
    leaf("name", "ilike", term.clone())
}

/// The domain a priority search runs on, with the sudo flag of its
/// `(Channel.sudo(), domain)` / `(Channel, domain)` pair.
struct PrioritySearch {
    sudo: bool,
    domain: Value,
}

/// `search(self, term, limit=10)` (search.py:12, `@mail_route
/// ("/discuss/search", methods=["POST"], type="jsonrpc", auth="public")`).
fn search_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        // `def search(self, term, limit=10)` — the default of the signature
        let term = args.kwargs.req("term")?.clone();
        let limit = args.kwargs.opt_int("limit")?.unwrap_or(10);
        let channel = env.model("discuss.channel");
        // `request.env.user.all_group_ids.ids`
        let all_group_ids = env.user().recs("all_group_ids").await?;
        let group_ids =
            Value::from_vec(all_group_ids.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        let readable_own_domain = readable_own_domain(group_ids);
        let own_domain = own_domain();
        let name_ilike_domain = name_ilike_domain(&term);
        let mut name_ilike_domain_for_members = name_ilike_domain.clone();
        // `member_based_name_types = Channel._member_based_naming_channel_types()`
        let member_based_name_types = ret_value(
            channel.call("_member_based_naming_channel_types", &[], &Object::new()).await?,
            "discuss.channel._member_based_naming_channel_types",
        )?;
        if term.is_truthy() && member_based_name_types.is_truthy() {
            // Matched in Python: as a subquery, the names are searched over
            // every partner and guest.
            // sudo: discuss.channel - can read the nameless channels of the user to match their member names
            let unnamed_domain = and(
                and(own_domain.clone(), leaf("channel_type", "in", member_based_name_types.clone())),
                leaf("name", "=", v!(false)),
            );
            let unnamed_channels =
                channel.sudo(true).search(&unnamed_domain, 0, None, None).await?;
            // `Domain("channel_member_ids", "any", Domain("partner_id.name", "ilike", term)
            //  | Domain("guest_id.name", "ilike", term))` — the value is a domain
            let any_member_name = leaf(
                "channel_member_ids",
                "any",
                or(leaf("partner_id.name", "ilike", term.clone()), leaf("guest_id.name", "ilike", term.clone())),
            );
            let matched_ids: Vec<Value> = unnamed_channels
                .filtered_domain(&Domain::new(&any_member_name)?)
                .await?
                .ids()
                .iter()
                .map(Id::to_value)
                .collect();
            name_ilike_domain_for_members =
                or(name_ilike_domain_for_members, leaf("id", "in", Value::from_vec(matched_ids)));
        }
        let channel_type_domain = leaf("channel_type", "!=", v!("chat"));
        let base_domain = and(name_ilike_domain, channel_type_domain.clone());
        let base_domain_for_members =
            and(and(name_ilike_domain_for_members, channel_type_domain.clone()), readable_own_domain);
        // sudo: discuss.channel - can search the channels of the user without the membership rule, which
        // inlines the ids of all of them; readable_own_domain applies what that rule restricts
        let priority_searches = [
            PrioritySearch {
                sudo: true,
                // Python: `Domain("channel_member_ids", "any!", [("is_self", "=", True),
                //  ("is_favorite", "=", True)])` — the legacy list form is `any`
                domain: and(
                    base_domain_for_members.clone(),
                    leaf(
                        "channel_member_ids",
                        "any",
                        v!([v!(["is_self", "=", true]), v!(["is_favorite", "=", true])]),
                    ),
                ),
            },
            PrioritySearch { sudo: true, domain: and(base_domain_for_members, own_domain) },
            PrioritySearch { sudo: false, domain: base_domain },
        ];
        // `channels = Channel`
        let mut channels = channel.clone();
        for search in &priority_searches {
            let remaining_limit = limit - channels.len() as i64;
            if remaining_limit <= 0 {
                break;
            }
            // We are using _search to avoid the default order that is
            // automatically added by the search method. "Order by" makes the
            // query really slow.
            let model = if search.sudo { channel.sudo(true) } else { channel.clone() };
            let channels_ids =
                Value::from_vec(channels.ids().iter().map(Id::to_value).collect::<Vec<_>>());
            let search_domain = and(leaf("id", "not in", channels_ids), search.domain.clone());
            let query = model
                ._search(&Domain::new(&search_domain)?, 0, Some(remaining_limit), None, true, false)
                .await?;
            // `channels |= Channel.browse(query)` — the port materializes the
            // query ids where Python keeps the `Query` in the recordset
            let ids = query.get_result_ids().await?;
            channels = channels.union_one(&channel.browse(ids))?;
        }
        // `store = Store().add(channels, "_store_channel_fields")
        //  .add(channels.self_member_id, ["is_favorite"])`
        let store = Store::new(None, None, None, None).await?;
        store
            .add(Some(&channels), Fields::Method("_store_channel_fields".to_string()), false, None, false)
            .await?;
        let self_member = channels.mapped_recs("self_member_id").await?;
        store
            .add(
                Some(&self_member),
                Fields::List(vec![FieldItem::Name("is_favorite".to_string())]),
                false,
                None,
                false,
            )
            .await?;
        // `request.env["res.partner"]._search_for_channel_invite(store, search_term=term, limit=limit)`
        let mut kwargs = Object::new();
        kwargs.insert("search_term".into(), term);
        kwargs.insert("limit".into(), Value::from(limit));
        env.model("res.partner")
            .call("_search_for_channel_invite", &[Store::to_value(&store)], &kwargs)
            .await?;
        Ok(req.make_json_response(&store_as_dict(&store)?, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/discuss/search", methods=["POST"], type="jsonrpc",
/// auth="public")` route of `search`.
fn search() -> Vec<Route> {
    make_mail_route(
        &["/discuss/search"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        Some(&["term", "limit"]),
        "<function odoo.addons.mail.controllers.discuss.search.SearchController.search>",
        endpoint_of(search_endpoint),
    )
}

/// The routes of `search.py`, in the order of the Python decorators.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(search());
    routes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The route metadata against the Python decorator: `@mail_route
    /// ("/discuss/search", methods=["POST"], type="jsonrpc", auth="public")`.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        assert_eq!(routes.len(), 1);
        let route = &routes[0];
        assert_eq!(route.path, "/discuss/search");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::JsonRpc));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));
        assert_eq!(route.cors, None);
    }

    /// The domain leaves parse back into the conditions of the Python
    /// `Domain` objects: the field, the operator, the value.
    #[test]
    fn domain_shapes() {
        // `Domain("channel_type", "!=", "channel")`
        let domain = Domain::new(&leaf("channel_type", "!=", v!("channel"))).unwrap();
        assert!(domain.is_condition("channel_type", &["!="], None));
        // `Domain("name", "ilike", term)`
        let domain = Domain::new(&name_ilike_domain(&v!("bob"))).unwrap();
        assert!(domain.is_condition("name", &["ilike"], None));
        // `Domain("channel_member_ids", "any!", [("is_self", "=", True)])` —
        // the legacy list form of the same condition is `any`
        let domain = Domain::new(&own_domain()).unwrap();
        assert!(domain.is_condition("channel_member_ids", &["any"], None));
        // `Domain("name", "=", False)` — a condition on `name`, not the FALSE domain
        let domain = Domain::new(&leaf("name", "=", v!(false))).unwrap();
        assert!(!domain.is_false());
    }

    /// `readable_own_domain`: the `|` of the three leaves
    /// (channel_type, group_public_id, group_public_id).
    #[test]
    fn readable_own_domain_shape() {
        let domain = Domain::new(&readable_own_domain(v!([1, 2]))).unwrap();
        // the `|` of three leaves: three conditions, not a single one
        assert_eq!(domain.iter_conditions().len(), 3);
        assert!(!domain.is_condition("channel_type", &["!="], None));
        // each operand keeps its Python shape
        assert!(
            Domain::new(&leaf("channel_type", "!=", v!("channel")))
                .unwrap()
                .is_condition("channel_type", &["!="], None)
        );
        assert!(
            Domain::new(&leaf("group_public_id", "=", v!(false)))
                .unwrap()
                .is_condition("group_public_id", &["="], None)
        );
        assert!(
            Domain::new(&leaf("group_public_id", "in", v!([1, 2])))
                .unwrap()
                .is_condition("group_public_id", &["in"], None)
        );
    }

    /// The `|=` of `name_ilike_domain_for_members`: the `id in matched_ids`
    /// leaf joins the name ilike.
    #[test]
    fn name_ilike_or_ids_shape() {
        let domain = or(name_ilike_domain(&v!("bob")), leaf("id", "in", v!([4, 5])));
        let domain = Domain::new(&domain).unwrap();
        assert_eq!(domain.iter_conditions().len(), 2);
        assert!(!domain.is_condition("name", &["ilike"], None));
        // each operand keeps its Python shape
        assert!(Domain::new(&name_ilike_domain(&v!("bob"))).unwrap().is_condition("name", &["ilike"], None));
        assert!(Domain::new(&leaf("id", "in", v!([4, 5]))).unwrap().is_condition("id", &["in"], None));
    }

    /// The `&` combinator of `base_domain_for_members` keeps every operand.
    #[test]
    fn and_keeps_every_operand() {
        let domain = and(
            and(name_ilike_domain(&v!("bob")), leaf("channel_type", "!=", v!("chat"))),
            readable_own_domain(v!([])),
        );
        let domain = Domain::new(&domain).unwrap();
        assert_eq!(domain.iter_conditions().len(), 5);
    }

    /// `term.is_truthy()` gates the member-based branch like the Python
    /// `if term and member_based_name_types`.
    #[test]
    fn term_truthiness_gates_the_member_branch() {
        assert!(!v!("").is_truthy());
        assert!(v!("bob").is_truthy());
        assert!(!v!([]).is_truthy());
        assert!(v!(["channel"]).is_truthy());
    }
}
