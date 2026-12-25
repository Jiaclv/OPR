//! Port of `odoo/addons/portal/controllers/portal.py` (unit portal-ctl-mail).
//!
//! The customer portal: the module-level helpers (`pager`, `get_records_pager`,
//! `_build_url_w_params`, `get_error`) and the `CustomerPortal` controller —
//! the `/my` dashboard and counters, the address book (`/my/address*`), the
//! profile/security pages, the attachment removal and the document access /
//! page-view / report helpers the other addons call.
//!
//! STATUS: partial — `get_portal_partner` (unit `portal-tls-utils`) is a
//! `todo!()` seam where the Python calls it; the model calls are dynamic
//! (`req.env()?.model(..).call(..)`). The `get_error` callable of the
//! security page values cannot cross the `Value` render context (see the
//! status file).

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_http::requestlib::{json_dumps, Request};
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_http::stream::content_disposition;
use odoo_orm::fields::FieldType;
use odoo_orm::identifiers::Id;
use odoo_orm::records::Records;
use odoo_tools::misc::{clean_context, consteq_str, str2bool};
use regex::Regex;

use super::{
    field_description_string, has_field, has_method, int_or_none, required_kw, render_template,
    ret_object, ret_records, ret_value, urls, value_isdigit,
};

/// `_items_per_page = 80` — the default pagination size of the portal pages
/// (used by the overrides of the other addons).
pub const ITEMS_PER_PAGE: i64 = 80;

/// `re.sub(r'\W+', '_', ...)` of `_get_http_headers`.
static NON_WORD_PLUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\W+").unwrap());

//
// Misc tools (the module-level functions of portal.py).
//

/// `pager(url, total, page=1, step=30, scope=5, url_args=None)`: generate a
/// dict with required value to render `website.pager` template.
///
/// This method computes url, page range to display, ... in the pager.
///
/// Enhanced pager logic for SEO optimization:
/// - Shows first and last page in pagination
/// - Shows current page with -1 and +1 neighbors
/// - Adds ellipses when necessary
///
/// :param str url : base url of the page link
/// :param int total : number total of item to be splitted into pages
/// :param int page : current page
/// :param int step : item per page
/// :param int scope : number of page to display on pager (unused, as in the
///                    Python body)
/// :param dict url_args : additionnal parameters to add as query params to
///                        page url
/// :returns dict
pub fn pager(url: &str, total: i64, page: &Value, step: i64, _scope: i64, url_args: Option<&Object>) -> Object {
    // Compute Pager
    let page_count = ((total as f64) / (step as f64)).ceil() as i64;

    // page = max(1, min(int(page if str(page).isdigit() else 1), page_count))
    let raw_page = if value_isdigit(page) { page.to_i64().unwrap_or(1) } else { 1 };
    let page = 1.max(raw_page.min(page_count));

    let page_previous = 1.max(page - 1);
    let page_next = page_count.min(page + 1);

    let get_url = |page: i64| -> String {
        let mut url_string =
            if page > 1 { format!("{url}/page/{page}") } else { url.to_string() };
        // `if url_args:` — a non-empty dict
        if url_args.is_some_and(|args| !args.is_empty()) {
            url_string = format!("{url_string}?{}", odoo_http::requestlib::url_encode(url_args.unwrap()));
        }
        url_string
    };

    // Build page list based on conditions
    let page_list: Vec<Value> = if page_count <= 5 {
        (1..=page_count).map(Value::from).collect()
    } else if page <= 3 {
        vec![v!(1), v!(2), v!(3), v!(4), v!("…"), Value::from(page_count)]
    } else if page >= page_count - 2 {
        let mut page_list = vec![v!(1), v!("…")];
        page_list.extend((page_count - 3..=page_count).map(Value::from));
        page_list
    } else {
        vec![
            v!(1),
            v!("…"),
            Value::from(page - 1),
            Value::from(page),
            Value::from(page + 1),
            v!("…"),
            Value::from(page_count),
        ]
    };

    let page_value = Value::from(page);
    let pages = page_list
        .iter()
        .map(|p| {
            match p.as_str() {
                Some("…") => vals! {"num": p.clone(), "url": null, "is_current": p.py_eq(&page_value)},
                _ => vals! {
                    "num": p.clone(),
                    "url": get_url(p.to_i64().unwrap_or(1)),
                    "is_current": p.py_eq(&page_value),
                },
            }
        })
        .collect::<Vec<_>>();

    let page_entry = |page: i64| -> Object { vals! {"url": get_url(page), "num": page} };

    vals! {
        "page_count": page_count,
        "offset": (page - 1) * step,
        "page": page_entry(page),
        "page_first": page_entry(1),
        "page_previous": page_entry(page_previous),
        "page_next": page_entry(page_next),
        "page_last": page_entry(page_count),
        "pages": pages,
    }
}

/// `get_records_pager(ids, current)`: the previous / next records of the
/// record `current` in the `ids` history, as the templates use them.
///
/// The recordsets of the Python result travel as ids (the render-values
/// convention, docs/ORM_DESIGN.md §14).
pub async fn get_records_pager(ids: &[i64], current: &Records) -> OdooResult<Object> {
    // `current.id in ids`: a new id is never in the history
    let current_id = match current.id() {
        Ok(Id::Db(id)) => id,
        _ => return Ok(Object::new()),
    };
    let has_website_url = super::has_field(current, "website_url");
    let has_access_url = super::has_field(current, "access_url");
    if !ids.contains(&current_id) || !(has_website_url || has_access_url) {
        return Ok(Object::new());
    }
    let attr_name = if has_access_url { "access_url" } else { "website_url" };
    let idx = ids.iter().position(|&id| id == current_id).expect("current.id in ids");
    let prev_record = if idx != 0 { Some(current.browse(ids[idx - 1])) } else { None };
    let next_record = if idx < ids.len() - 1 { Some(current.browse(ids[idx + 1])) } else { None };

    // prev_url / next_url: the access url (with a fresh token), the plain url,
    // or the record itself (ids)
    let side_url = |rec: &Option<Records>, url: Value, token: Value| -> Value {
        if url.is_truthy() && attr_name == "access_url" {
            Value::from(format!("{}?access_token={}", url.to_string(), token.to_string()))
        } else if url.is_truthy() {
            url
        } else {
            match rec {
                Some(rec) => Value::from(rec.int_ids().unwrap_or_default()),
                None => Value::Bool(false),
            }
        }
    };

    let prev_url = match &prev_record {
        Some(rec) => {
            let url = rec.get(attr_name).await?;
            let token = if url.is_truthy() && attr_name == "access_url" {
                ret_value(rec.call("_portal_ensure_token", &[], &Object::new()).await?)?
            } else {
                null
            };
            side_url(&prev_record, url, token)
        }
        None => Value::Bool(false),
    };
    let next_url = match &next_record {
        Some(rec) => {
            let url = rec.get(attr_name).await?;
            let token = if url.is_truthy() && attr_name == "access_url" {
                ret_value(rec.call("_portal_ensure_token", &[], &Object::new()).await?)?
            } else {
                null
            };
            side_url(&next_record, url, token)
        }
        None => Value::Bool(false),
    };

    Ok(vals! {"prev_record": prev_url, "next_record": next_url})
}

/// `_build_url_w_params(url_string, query_params, remove_duplicates=True)`:
/// rebuild a string url based on url_string and correctly compute query
/// parameters using those present in the url and those given by
/// query_params. Having duplicates in the final url is optional. For example:
///
///  * url_string = '/my?foo=bar&error=pay'
///  * query_params = {'foo': 'bar2', 'alice': 'bob'}
///  * if remove duplicates: result = '/my?foo=bar2&error=pay&alice=bob'
///  * else: result = '/my?foo=bar&foo=bar2&error=pay&alice=bob'
pub fn _build_url_w_params(url_string: &str, query_params: &Object, remove_duplicates: bool) -> String {
    let url = urls::ParsedUrl::parse(url_string);
    let query = if remove_duplicates {
        // convert to standard dict instead of werkzeug multidict to remove
        // duplicates automatically — `MultiDict.to_dict()` keeps the first
        // value of each key
        let mut url_params: Object = Object::new();
        for (key, value) in url.decode_query() {
            url_params.entry(key).or_insert(Value::from(value));
        }
        for (key, value) in query_params {
            url_params.insert(key.clone(), value.clone());
        }
        odoo_http::requestlib::url_encode(&url_params)
    } else {
        let mut url_params = url.decode_query();
        for (key, value) in query_params {
            url_params.push((key.clone(), value.to_string()));
        }
        urls::url_encode_pairs(&url_params, false)
    };
    url.replace_query(&query)
}

/// `get_error(e, path='')`: recursively dereferences `path` (a
/// period-separated sequence of dict keys) in `e` (an error dict or value),
/// returns the final resolution IIF it's an str, otherwise returns None.
pub fn get_error(e: &Value, path: &str) -> Option<String> {
    let mut e = e;
    // `for k in (path.split('.') if path else [])`
    for k in path.split('.').filter(|part| !part.is_empty()) {
        let Value::Object(dict) = e else {
            return None;
        };
        e = dict.get(k)?;
    }
    e.as_str().map(str::to_string)
}

//
// The CustomerPortal controller (portal.py:151).
//

/// `_prepare_portal_layout_values()`: values for /my/* templates rendering.
///
/// Does not include the record counts. The recordsets travel as ids.
async fn _prepare_portal_layout_values(req: &Request) -> OdooResult<Object> {
    let env = req.env()?;
    // get customer sales rep
    let mut sales_user_sudo = env.model("res.users");
    let partner_sudo = env.user().recs("partner_id").await?;
    let is_public_of = |user: &Records| {
        let user = user.clone();
        async move {
            if user.is_empty() {
                // `user and not user._is_public()` short-circuits on the empty recordset
                return Ok::<bool, OdooError>(false);
            }
            Ok(ret_value(user.call("_is_public", &[], &Object::new()).await?)?.is_truthy())
        }
    };
    let user_id = partner_sudo.recs("user_id").await?;
    if !user_id.is_empty() && !is_public_of(&user_id).await? {
        sales_user_sudo = user_id;
    } else {
        let fallback_sales_user = partner_sudo.recs("commercial_partner_id").await?.recs("user_id").await?;
        if !fallback_sales_user.is_empty() && !is_public_of(&fallback_sales_user).await? {
            sales_user_sudo = fallback_sales_user;
        }
    }

    let portal_entry = env.model("portal.entry");
    // portal_entries = dict(PortalEntry._read_group(..., groupby=["category"],
    //     aggregates=['id:recordset'])) — the row tuples are (category, ids)
    let rows = ret_value(
        portal_entry
            .call(
                "_read_group",
                &[v!([v!(["show_in_portal", "=", true])])],
                &vals! {"groupby": v!(["category"]), "aggregates": v!(["id:recordset"])},
            )
            .await?,
    )?;
    let mut portal_entries: Object = Object::new();
    for row in rows.as_slice().unwrap_or_default() {
        let Some(parts) = row.as_slice() else {
            return Err(OdooError::internal("_read_group did not return row tuples"));
        };
        let category = parts.first().cloned().unwrap_or(null);
        let entries = parts.get(1).cloned().unwrap_or(null);
        portal_entries.insert(category.to_string(), entries);
    }
    // PortalEntry.concat(entries for category, entries in portal_entries.items()
    //     if category != 'alert').sorted()
    let mut cards: Vec<Records> = Vec::new();
    for (category, entries) in &portal_entries {
        if category != "alert" {
            let ids = entries
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(Value::to_i64)
                .collect::<Vec<_>>();
            cards.push(portal_entry.browse(ids));
        }
    }
    let portal_cards = portal_entry.concat(cards)?.sorted(None, false).await?;
    let portal_hidden_cards = portal_entry
        .search(
            &v!([v!(["category", "!=", "alert"]), v!(["show_in_portal", "=", false])]),
            0,
            None,
            None,
        )
        .await?;
    Ok(vals! {
        "sales_user": sales_user_sudo.int_ids()?,
        "page_name": "home",
        "portal_entries": portal_entries,
        "portal_cards": portal_cards.int_ids()?,
        "portal_hidden_cards": portal_hidden_cards.int_ids()?,
    })
}

/// `_prepare_portal_counter_values(counter)`: return the values needed to
/// compute the record count of the given badge counter in portal.
///
/// Override to return a tuple with:
/// - the model name on which to execute the search_count,
/// - the record domain,
/// - the access level required as a string, or 'sudo'
///
/// (the base implementation returns no counter; the overrides of the other
/// addons replace this function).
fn _prepare_portal_counter_values(_counter: &str) -> (Value, Value, Value) {
    (Value::Bool(false), Value::Bool(false), Value::Bool(false))
}

/// The body of `counters(self, counters, **kw)`: compute each badges record
/// count for /my & /my/home routes template rendering.
///
/// :param dict counters: Dictionary mapping the displayed badges to their
///     entry category.
/// :return dict: Dictionary mapping the displayed badges to their record count.
async fn _counters(req: &Request, counters: &Object) -> OdooResult<Object> {
    let env = req.env()?;
    let mut res = Object::new();
    for (counter, category) in counters {
        let (model_name, domain, access) = _prepare_portal_counter_values(counter);
        let mut count = Value::Int(0);
        if model_name.is_truthy() {
            let model_name = model_name.as_str().unwrap_or_default().to_string();
            let model = env.model(&model_name).sudo(env.su() || access.as_str() == Some("sudo"));
            // if access == 'sudo' or not isinstance(access, str) or Model.has_access(access)
            let allowed = if access.as_str() == Some("sudo") || access.as_str().is_none() {
                true
            } else {
                model.has_access(access.as_str().unwrap_or_default()).await?
            };
            if allowed {
                // Need precise count for alerts and discuss unread messages,
                // else only need to know if there's one matching record or not
                // to display the card.
                let precise_count = counter == "discuss_count" || category.as_str() == Some("alert");
                count = Value::from(
                    model
                        .search_count(&domain, if precise_count { None } else { Some(1) })
                        .await?,
                );
            }
        }
        res.insert(counter.clone(), count);
    }
    // For performance, cache counters as boolean to prevent recomputing the
    // card visibility on each refresh.
    let mut session = req.session();
    let mut cache: Object = session
        .get("portal_counters")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (key, value) in &res {
        if key.ends_with("_count") {
            cache.insert(key.clone(), Value::Bool(value.is_truthy()));
        }
    }
    let stored = session.get("portal_counters").cloned().unwrap_or(null);
    if !stored.py_eq(&Value::Object(cache.clone())) {
        session.set("portal_counters", Value::Object(cache));
        req.set_session(session);
    }
    Ok(res)
}

/// `counters(self, counters, **kw)` — `/my/counters` (`type='jsonrpc'`).
async fn counters(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let counters = required_kw(&args.kwargs, "counters", "counters")?
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal("counters must be a dict"))?;
    let res = _counters(req, &counters).await?;
    req.make_json_response(&Value::Object(res), Default::default(), None, 200).await
}

/// `home(self, **kw)` — `/my` and `/my/home`.
async fn home(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let mut values = _prepare_portal_layout_values(req).await?;
    // values.update(self.counters({}))
    for (key, value) in _counters(req, &Object::new()).await? {
        values.insert(key, value);
    }
    render_template(req, "portal.portal_my_home", Some(values)).await
}

/// `account(self, **kwargs)` — `/my/account`.
async fn account(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let values = _prepare_my_account_rendering_values(req, Some("/my"), &args.kwargs).await?;
    let mut response = render_template(req, "portal.portal_my_details", Some(values)).await?;
    // response.headers['X-Frame-Options'] = 'SAMEORIGIN'
    // response.headers['Content-Security-Policy'] = "frame-ancestors 'self'"
    set_header(&mut response, "X-Frame-Options", "SAMEORIGIN")?;
    set_header(&mut response, "Content-Security-Policy", "frame-ancestors 'self'")?;
    Ok(response)
}

/// `response.headers[name] = value` on a `Response`.
fn set_header(response: &mut Response, name: &'static str, value: &str) -> OdooResult<()> {
    let value = value
        .parse()
        .map_err(|e| OdooError::internal(format!("invalid header {name}: {e}")))?;
    response.headers_mut().insert(name, value);
    Ok(())
}

/// `_prepare_my_account_rendering_values(redirect='/my', **kwargs)`: prepare
/// the rendering values for the /my/account route template.
///
/// :param str redirect: route to redirect to after the address update
/// :param dict kwargs: unused parameters available for overrides
/// :return: The rendering values
async fn _prepare_my_account_rendering_values(
    req: &Request,
    redirect: Option<&str>,
    kwargs: &Object,
) -> OdooResult<Object> {
    let redirect = redirect.unwrap_or("/my");
    let partner_sudo = req.env()?.user().recs("partner_id").await?;
    let mut values = _prepare_portal_layout_values(req).await?;
    for (key, value) in _prepare_address_form_values(
        req,
        &partner_sudo,
        "billing",
        // Main address should always have delivery & billing information set
        true,
        redirect,
        kwargs,
    )
    .await?
    {
        values.insert(key, value);
    }
    values.insert("page_name".to_string(), v!("my_details"));
    Ok(values)
}

/// `my_addresses(self, **query_params)` — `/my/addresses`: display the user's
/// addresses.
async fn my_addresses(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let partner_sudo = env.user().recs("partner_id").await?; // env.user is always sudoed
    let address_data = _prepare_address_data(req, &partner_sudo, &args.kwargs).await?;
    let has_invoice_type_address = {
        let billing_ids = address_data
            .get("billing_addresses")
            .and_then(Value::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(Value::to_i64)
            .collect::<Vec<_>>();
        let mut found = false;
        for address in env.model("res.partner").browse(billing_ids).iter() {
            if address.get("type").await?.as_str() == Some("invoice") {
                found = true;
                break;
            }
        }
        found
    };
    let mut values = Object::new();
    values.insert("partner_sudo".into(), Value::from_vec(partner_sudo.int_ids()?));
    for (key, value) in address_data {
        values.insert(key, value);
    }
    values.insert("page_name".into(), v!("my_addresses"));
    // One unique address
    values.insert("use_delivery_as_billing".into(), Value::Bool(!has_invoice_type_address));
    values.insert("address_url".into(), v!("/my/address"));
    render_template(req, "portal.my_addresses", Some(values)).await
}

/// `_prepare_address_data(partner_sudo, **kwargs)`: provide the data of the
/// current customer addresses.
///
/// Gives the addresses the customer can use, including:
///     * his own addresses
///     * the addresses belonging to his commercial partner, if complete
///       because he cannot edit those addresses.
///
/// :param res.partner partner_sudo: The current user partner.
/// :param dict kwargs: Forwarded to underlying methods and available for
///     potential overrides.
/// :return: A dictionary holding the current customer billing and delivery
///     addresses (the recordsets travel as ids).
async fn _prepare_address_data(_req: &Request, partner_sudo: &Records, kwargs: &Object) -> OdooResult<Object> {
    let partner_sudo = partner_sudo.with_context(vals! {"show_address": 1});
    let commercial_partner_sudo = partner_sudo.recs("commercial_partner_id").await?;
    let commercial_ids = commercial_partner_sudo.int_ids()?;
    let billing_partners_sudo = partner_sudo
        .search(
            &v!([
                v!(["id", "child_of", commercial_ids.clone()]),
                "|",
                v!(["type", "in", v!(["invoice", "other"])]),
                v!(["id", "=", commercial_ids.first().copied().unwrap_or(0)]),
            ]),
            0,
            None,
            Some("id desc"),
        )
        .await?
        .union_one(&partner_sudo)?;
    let delivery_domain = ret_value(
        commercial_partner_sudo
            .call("_get_delivery_address_domain", &[], &Object::new())
            .await?,
    )?;
    let delivery_partners_sudo = partner_sudo
        .search(&delivery_domain, 0, None, Some("id desc"))
        .await?
        .union_one(&partner_sudo)?;

    let (mut billing_partners_sudo, mut delivery_partners_sudo) =
        (billing_partners_sudo, delivery_partners_sudo);
    if partner_sudo != commercial_partner_sudo {
        // Child of the commercial partner. Don't display the commercial
        // partner's addresses if they are not complete, as its children can't
        // edit them.
        if !ret_value(
            commercial_partner_sudo
                .call("_check_billing_address", &[], kwargs)
                .await?,
        )?
        .is_truthy()
        {
            let commercial_id = commercial_partner_sudo.id()?;
            billing_partners_sudo = billing_partners_sudo
                .filtered(|p| {
                    let commercial_id = commercial_id.clone();
                    Box::pin(async move { Ok(p.id()? != commercial_id) })
                })
                .await?;
        }
        if !ret_value(
            commercial_partner_sudo
                .call("_check_delivery_address", &[], kwargs)
                .await?,
        )?
        .is_truthy()
        {
            let commercial_id = commercial_partner_sudo.id()?;
            delivery_partners_sudo = delivery_partners_sudo
                .filtered(|p| {
                    let commercial_id = commercial_id.clone();
                    Box::pin(async move { Ok(p.id()? != commercial_id) })
                })
                .await?;
        }
    }

    Ok(vals! {
        "billing_addresses": billing_partners_sudo.int_ids()?,
        "delivery_addresses": delivery_partners_sudo.int_ids()?,
    })
}

/// `portal_address(...)` — `/my/address` (`methods=['GET']`): display the
/// address form.
///
/// A partner and/or an address type can be given through the query string
/// params to specify which address to update or create, and its type.
///
/// :param str partner_id: The partner to update with the address form, if
///     any, as a `res.partner` id.
/// :param str address_type: The type of the address: 'billing' or 'delivery'.
/// :param str use_delivery_as_billing: Whether the provided address should be
///     used as both the delivery and the billing address. 'true' or 'false'.
/// :param dict query_params: The additional query string parameters forwarded
///     to `_prepare_address_form_values`.
/// :return: The rendered address form.
async fn portal_address(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let kwargs = &args.kwargs;
    // partner_id = partner_id and int(partner_id)
    let partner_id = int_or_none(&kwargs.get("partner_id").cloned().unwrap_or(null))?;
    let address_type = kwargs.opt_str("address_type")?.unwrap_or("billing").to_string();
    let raw_use_delivery =
        kwargs.get("use_delivery_as_billing").filter(|value| value.is_truthy()).cloned().unwrap_or(v!("false"));
    let use_delivery_as_billing = str2bool(&raw_use_delivery, None)?;

    let env = req.env()?;
    let partner_sudo = env
        .model("res.partner")
        .with_context(vals! {"show_address": 1})
        .sudo(true)
        .browse(partner_id.map(Id::Db).into_iter().collect::<Vec<Id>>());

    if !partner_sudo.is_empty()
        && !ret_value(
            partner_sudo
                .call("_can_be_edited_by_current_customer", &[], &Object::new())
                .await?,
        )?
        .is_truthy()
    {
        // Python: `raise Forbidden()` (werkzeug, HTTP 403)
        return Err(OdooError::access("403 Forbidden: You don't have the permission to access the requested resource."));
    }

    // `_prepare_address_form_values(partner_sudo, address_type=..,
    //     use_delivery_as_billing=.., **query_params)` — the remaining query
    // params are the kwargs
    let mut form_kwargs = kwargs.clone();
    form_kwargs.shift_remove("partner_id");
    form_kwargs.shift_remove("address_type");
    form_kwargs.shift_remove("use_delivery_as_billing");
    let mut address_form_values =
        _prepare_address_form_values(req, &partner_sudo, &address_type, use_delivery_as_billing, "", &form_kwargs)
            .await?;
    address_form_values.insert("page_name".into(), v!("address_form"));
    render_template(req, "portal.address_management", Some(address_form_values)).await
}

/// `_prepare_address_form_values(partner_sudo, address_type='billing',
/// use_delivery_as_billing=False, callback='', **kwargs)`: prepare the
/// rendering values of the address form.
///
/// :param partner_sudo: The partner whose address to update through the
///     address form (empty for a new address).
/// :param str address_type: The type of the address: 'billing' or 'delivery'.
/// :param bool use_delivery_as_billing: Whether the provided address should
///     be used as both the billing and the delivery address.
/// :param str callback: The URL to redirect to in case of successful address
///     creation/update.
/// :param dict kwargs: additional parameters, forwarded to other methods as
///     well.
/// :return: The address page values (the recordsets travel as ids).
async fn _prepare_address_form_values(
    req: &Request,
    partner_sudo: &Records,
    address_type: &str,
    use_delivery_as_billing: bool,
    callback: &str,
    kwargs: &Object,
) -> OdooResult<Object> {
    let env = req.env()?;
    let res_partner = env.model("res.partner");
    let current_partner = ret_records(
        res_partner
            .call("_get_current_partner", &[], kwargs)
            .await?,
    )?;
    let commercial_partner = current_partner.recs("commercial_partner_id").await?; // handling commercial fields
    let has_confirmed_documents = if current_partner.is_empty() {
        false
    } else {
        ret_value(current_partner.call("_has_confirmed_documents", &[], &Object::new()).await?)?
            .is_truthy()
    };

    let (country_sudo, state_sudo, city_sudo, email, phone, is_main_address, is_main_contact) =
        if !partner_sudo.is_empty() {
            // When editing an existing address, display this record values, even if empty
            let is_main_address = partner_sudo == &current_partner;
            let is_main_contact = is_main_address
                && ret_value(current_partner.call("_is_main_contact", &[], &Object::new()).await?)?
                    .is_truthy();
            (
                partner_sudo.recs("country_id").await?,
                partner_sudo.recs("state_id").await?,
                partner_sudo.recs("city_id").await?,
                partner_sudo.get("email").await?,
                partner_sudo.get("phone").await?,
                is_main_address,
                is_main_contact,
            )
        } else {
            // When creating a new address, use existing customer values as default values
            let country = current_partner.recs("country_id").await?;
            let country = if country.is_empty() { _get_default_country(req, kwargs).await? } else { country };
            (
                country,
                current_partner.recs("state_id").await?,
                current_partner.recs("city_id").await?,
                current_partner.get("email").await?,
                current_partner.get("phone").await?,
                // Commercial fields can only be updated on main customer address, so they can
                // only be updated on new addresses if it's gonna be the customer main address
                current_partner.is_empty(),
                current_partner.is_empty(),
            )
        };

    let mut commercial_fields_warning = String::new();
    let mut commercial_address_update_url = String::new();
    let mut vat_warning = String::new();
    if !is_main_address {
        commercial_fields_warning =
            "The company name and VAT number can only be updated on your main account.".to_string();
        commercial_address_update_url = "/my/account?redirect=/my/addresses".to_string();
    } else if !is_main_contact {
        commercial_fields_warning =
            "The company billing details can only be updated on the company account.".to_string();
    } else if current_partner.get("vat").await?.is_truthy() && has_confirmed_documents {
        vat_warning = "Updating VAT number is not allowed once document(s) have been issued for \
                       your account. Please contact us directly for this operation."
            .to_string();
    }

    let state_id = id_or_false(&state_sudo);
    let enforce_city = ret_value(country_sudo.call("_enforce_city_choice", &[], &Object::new()).await?)?
        .is_truthy();
    let cities_data = if enforce_city {
        // country_sudo._get_cities_data(state_sudo.id)
        ret_value(
            country_sudo
                .call("_get_cities_data", &[state_id.clone()], &Object::new())
                .await?,
        )?
    } else {
        Value::Bool(false)
    };
    let can_edit_country = partner_sudo.recs("country_id").await?.is_empty()
        || ret_value(partner_sudo.call("_can_edit_country", &[], &Object::new()).await?)?.is_truthy();
    let country_warning = if !can_edit_country {
        "Changing country is not allowed once document(s) have been issued for your account. \
         Please contact us directly for this operation."
            .to_string()
    } else {
        String::new()
    };

    // Form values
    let phone_code_value = country_sudo.get("phone_code").await?;
    let phone_code = if phone_code_value.py_eq(&Value::Int(0)) {
        String::new()
    } else {
        format!("+{}", phone_code_value.to_string())
    };
    let countries = if can_edit_country {
        env.model("res.country").sudo(true).search(&v!([]), 0, None, None).await?
    } else {
        country_sudo.clone()
    };
    let required_fields = ret_value(
        res_partner
            .call(
                "_get_required_address_fields",
                &[Value::from(address_type), id_or_false(&country_sudo)],
                &{
                    let mut kwargs = kwargs.clone();
                    kwargs.insert("use_delivery_as_billing".into(), Value::Bool(use_delivery_as_billing));
                    kwargs
                },
            )
            .await?,
    )?;

    Ok(vals! {
        // If set, customer is editing an existing address
        "partner_sudo": partner_sudo.int_ids()?,
        "partner_id": id_or_false(partner_sudo),
        "current_partner": current_partner.int_ids()?,
        "commercial_partner": commercial_partner.int_ids()?,
        "is_main_address": is_main_address,
        "discard_url": if callback.is_empty() { v!("/my/addresses") } else { Value::from(callback) },
        "address_type": address_type,
        "can_edit_commercial_fields": !has_confirmed_documents && is_main_contact,
        "commercial_address_update_url": commercial_address_update_url,
        "commercial_fields_warning": commercial_fields_warning,
        "country_warning": country_warning,
        "callback": callback,
        "is_used_as_billing": address_type == "billing" || use_delivery_as_billing,
        "required_fields": required_fields,
        "use_delivery_as_billing": use_delivery_as_billing,
        "zip_applicability": country_sudo.get("zip_applicability").await?,
        "zip_before_city": ret_value(country_sudo.call("_is_zip_before_city", &[], &Object::new()).await?)?,
        "vat_warning": vat_warning,
        "vat_label": ret_value(country_sudo.call("_get_vat_label", &[], &Object::new()).await?)?,
        "email": email,
        "phone": phone,
        "phone_code": phone_code,
        "country": country_sudo.int_ids()?,
        "countries": countries.int_ids()?,
        "state": state_sudo.int_ids()?,
        "states": country_sudo.recs("state_ids").await?.int_ids()?,
        "city": city_sudo.int_ids()?,
        "cities_data": cities_data,
    })
}

/// `_get_default_country(**kwargs)`: get country of current user country as
/// default.
async fn _get_default_country(req: &Request, _kwargs: &Object) -> OdooResult<Records> {
    Ok(req.env()?.user().recs("country_id").await?)
}

/// `portal_address_submit(partner_id=None, **form_data)` —
/// `/my/address/submit` (`methods=['POST']`): create or update an address
/// from portal and redirect to appropriate page.
///
/// If it succeeds, it returns the URL to redirect (client-side) to. If it
/// fails (missing or invalid information), it highlights the problematic form
/// input with the appropriate error message.
///
/// :param str partner_id: The partner whose address to update with the
///     address form, if any.
/// :param dict form_data: The form data to process as address values.
/// :return: A JSON-encoded feedback, with either the success URL or an error
///     message.
async fn portal_address_submit(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let mut form_data = args.kwargs.clone();
    // partner_id = partner_id and int(partner_id)
    let partner_id = int_or_none(&form_data.get("partner_id").cloned().unwrap_or(null))?;
    form_data.shift_remove("partner_id");

    let env = req.env()?;
    let partner_sudo = env
        .model("res.partner")
        .with_context(vals! {"show_address": 1})
        .sudo(true)
        .browse(partner_id.map(Id::Db).into_iter().collect::<Vec<Id>>());
    if !partner_sudo.is_empty()
        && !ret_value(
            partner_sudo
                .call("_can_be_edited_by_current_customer", &[], &Object::new())
                .await?,
        )?
        .is_truthy()
    {
        return Err(OdooError::access(
            "403 Forbidden: You don't have the permission to access the requested resource.",
        ));
    }

    let (_partner_sudo, feedback_dict) =
        _create_or_update_address(req, &partner_sudo, &mut form_data).await?;

    Ok(Response::new(json_dumps(&Value::Object(feedback_dict))))
}

/// `save_edited_profile(self, user_id, image_1920)` — `/my/profile/save`
/// (`type='jsonrpc'`, `methods=['POST']`): save the edited profile image.
///
/// :param int user_id: The identifier of the user whose profile is being
///     edited.
/// :param str image_1920: The new profile image in base64 format.
/// :return: Boolean indicating whether the write operation was successful.
async fn save_edited_profile(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let user_id = required_kw(&args.kwargs, "user_id", "save_edited_profile")?;
    let image_1920 = required_kw(&args.kwargs, "image_1920", "save_edited_profile")?;
    let env = req.env()?;
    if user_id != &env.user().id()?.to_value() {
        return Err(OdooError::user("You cannot edit another user's profile."));
    }
    env.user().write(vals! {"image_1920": image_1920.clone()}).await?;
    req.make_json_response(&v!(true), Default::default(), None, 200).await
}

/// `_create_or_update_address(partner_sudo, address_type='billing',
/// use_delivery_as_billing=False, callback='/my/addresses',
/// required_fields=False, verify_address_values=True, **form_data)`: create
/// or update an address if there is no error else return error dict.
///
/// :param partner_sudo: The partner whose address to update with the address
///     form, if any (empty for a creation).
/// :param str address_type: The type of the address: 'billing' or 'delivery'.
/// :param dict form_data: The form data to process as address values.
/// :param bool use_delivery_as_billing: Whether the provided address should
///     be used as both the billing and the delivery address. 'true' or
///     'false'.
/// :param str callback: The URL to redirect to in case of successful address
///     creation/update.
/// :param str required_fields: The additional required address values, as a
///     comma-separated list of `res.partner` fields.
/// :param bool verify_address_values: Whether we want to check the given
///     address values.
/// :return: Partner record and A JSON-encoded feedback, with either the
///     success URL or an error message.
async fn _create_or_update_address(
    req: &Request,
    partner_sudo: &Records,
    form_data: &mut Object,
) -> OdooResult<(Records, Object)> {
    // The named parameters of the Python signature, consumed out of form_data
    let address_type = form_data
        .get("address_type")
        .and_then(Value::as_str)
        .unwrap_or("billing")
        .to_string();
    form_data.shift_remove("address_type");
    let use_delivery_raw = form_data
        .get("use_delivery_as_billing")
        .filter(|value| value.is_truthy())
        .cloned()
        .unwrap_or(v!("false"));
    form_data.shift_remove("use_delivery_as_billing");
    let use_delivery_as_billing = str2bool(&use_delivery_raw, None)?;
    let callback = form_data
        .get("callback")
        .and_then(Value::as_str)
        .unwrap_or("/my/addresses")
        .to_string();
    form_data.shift_remove("callback");
    let required_fields = form_data
        .get("required_fields")
        .filter(|value| value.is_truthy())
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    form_data.shift_remove("required_fields");
    // `verify_address_values` is consumed out of the form data but never read
    // by the Python body (it is the override hook of the other addons).
    let _verify_address_values = form_data
        .get("verify_address_values")
        .map(Value::is_truthy)
        .unwrap_or(true);
    form_data.shift_remove("verify_address_values");

    let env = req.env()?;

    // Parse form data into address values, and extract incompatible data as
    // extra form data.
    let (mut address_values, extra_form_data) = _parse_form_data(req, form_data).await?;

    let partial_checkout = env
        .context()
        .get("partial_address_before_checkout")
        .is_some_and(Value::is_truthy);
    if !partner_sudo.is_empty() || !partial_checkout {
        // Validate the address values and highlights the problems in the
        // form, if any.
        let (invalid_fields, missing_fields, error_messages) = _validate_address_values(
            req,
            &mut address_values,
            partner_sudo,
            &address_type,
            use_delivery_as_billing,
            &required_fields,
            &extra_form_data,
        )
        .await?;
        if !error_messages.is_empty() {
            let mut invalid = invalid_fields;
            invalid.extend(missing_fields);
            invalid.sort();
            invalid.dedup();
            return Ok((
                partner_sudo.clone(),
                vals! {
                    "invalid_fields": invalid,
                    "messages": error_messages,
                },
            ));
        }
    }

    let parent_name_value = address_values.shift_remove("parent_name");

    let mut partner_context = clean_context(env.context());
    partner_context.insert("no_vat_validation".into(), Value::Bool(true)); // Already verified in _validate_address_values

    let partner_sudo = if partner_sudo.is_empty() {
        // Creation of a new address.
        _complete_address_values(req, &mut address_values, &address_type, use_delivery_as_billing, form_data).await?;
        let created = env
            .model("res.partner")
            .sudo(true)
            .with_context(partner_context.clone())
            .create(vec![address_values.clone()])
            .await?;
        if has_method(&created, "_onchange_phone_validation") {
            // The `phone_validation` module is installed.
            created.call("_onchange_phone_validation", &[], &Object::new()).await?;
        }
        created
    } else if !_are_same_addresses(req, &address_values, partner_sudo).await? {
        // If name is not changed then pop it from the address_values, as it
        // affects the bank account holder name
        let new_name = address_values
            .get("name")
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'name'"))?
            .to_string();
        let old_name = partner_sudo.get("name").await?.to_string();
        if new_name.trim() == old_name.trim() {
            address_values.shift_remove("name");
        }
        // Keep the same partner if nothing changed.
        partner_sudo
            .with_context(partner_context.clone())
            .write(address_values.clone())
            .await?;
        if address_values.contains_key("phone") && has_method(partner_sudo, "_onchange_phone_validation") {
            // The `phone_validation` module is installed.
            partner_sudo.call("_onchange_phone_validation", &[], &Object::new()).await?;
        }
        partner_sudo.clone()
    } else {
        // Keep the same partner if nothing changed.
        partner_sudo.clone()
    };

    if let Some(parent_name_value) = parent_name_value.filter(Value::is_truthy) {
        let commercial_partner = partner_sudo.recs("commercial_partner_id").await?;
        if commercial_partner.ne(&partner_sudo) {
            if commercial_partner.get("is_company").await?.is_truthy() {
                let parent_company = commercial_partner;
                if parent_company.get("name").await? != parent_name_value {
                    parent_company.set("name", parent_name_value).await?;
                }
            } else {
                let parent_id = partner_sudo.recs("parent_id").await?;
                let contact_children = partner_sudo
                    .recs("child_ids")
                    .await?
                    .filtered(|c| {
                        Box::pin(async move { Ok(c.get("type").await?.as_str() == Some("contact")) })
                    })
                    .await?;
                if parent_id.is_empty() && !contact_children.is_empty() {
                    if partner_sudo.get("name").await? != parent_name_value {
                        partner_sudo.set("name", parent_name_value).await?;
                    }
                } else {
                    // Current partner is an individual with no parent. To
                    // check whether created parent company should have all the
                    // accounting related details same as partner as in backend
                    let parent_company = ret_records(
                        partner_sudo
                            .with_context(partner_context.clone())
                            .call("_create_parent_from_name", &[parent_name_value], &Object::new())
                            .await?,
                    )?;
                    parent_company.set("is_company", true).await?;
                }
            }
        }
    }

    _handle_extra_form_data(&extra_form_data, &address_values);

    Ok((partner_sudo, vals! {"redirectUrl": callback}))
}

/// `_parse_form_data(form_data)`: parse the form data and return them
/// converted into address values and extra form data.
///
/// :param dict form_data: The form data to convert to address values.
/// :return: A tuple of converted address values and extra form data.
async fn _parse_form_data(req: &Request, form_data: &mut Object) -> OdooResult<(Object, Object)> {
    let mut address_values = Object::new();
    let mut extra_form_data = Object::new();

    let env = req.env()?;
    let res_partner = env.model("res.partner");
    let class = env.registry().get_model("res.partner")?;
    let authorized_partner_fields = ret_value(
        res_partner
            .call("_get_frontend_writable_fields", &[], &Object::new())
            .await?,
    )?;
    let all_additional_identifiers = ret_value(
        res_partner
            .call("_get_all_additional_identifiers_metadata", &[], &Object::new())
            .await?,
    )?;
    let is_authorized = |key: &str| {
        authorized_partner_fields
            .as_slice()
            .unwrap_or_default()
            .iter()
            .any(|name| name.as_str() == Some(key))
    };
    let is_additional_identifier = |key: &str| {
        all_additional_identifiers
            .as_object()
            .is_some_and(|identifiers| identifiers.contains_key(key))
    };

    for (key, value) in form_data.iter() {
        let value = match value {
            // if isinstance(value, str): value = value.strip()
            Value::Str(text) => Value::from(text.trim()),
            value => value.clone(),
        };
        if class.fields.contains_key(key) && is_authorized(key) {
            let field = class.get_field(key)?.clone();
            if field.ty == FieldType::Many2one && value.as_str().is_some_and(str_isdigit) {
                let id = value.as_str().unwrap_or_default().parse::<i64>().map_err(|_| {
                    OdooError::internal(format!(
                        "invalid literal for int() with base 10: '{}'",
                        value.as_str().unwrap_or_default()
                    ))
                })?;
                address_values.insert(key.clone(), field.convert_to_cache(&Value::from(id), &res_partner, true).await?);
            } else if field.ty == FieldType::Selection
                && value.as_str() == Some("")
                // An empty string from an HTML select means "no selection";
                // map it to False.
                && !odoo_orm::fields_selection::selection_get_values(&field, &res_partner)
                    .await?
                    .iter()
                    .any(|item| item.is_empty())
            {
                address_values.insert(key.clone(), Value::Bool(false));
            } else {
                // Always keep field values, even if falsy, as it might be for
                // resetting a field.
                address_values.insert(key.clone(), field.convert_to_cache(&value, &res_partner, true).await?);
            }
        } else {
            let key_upper = key.to_uppercase();
            if is_additional_identifier(&key_upper) {
                // Set the additional identifier values in the
                // `additional_identifiers` field of the address values. Empty
                // values are dropped, which clears them on the partner.
                if !address_values.contains_key("additional_identifiers") {
                    address_values.insert("additional_identifiers".into(), v!({}));
                }
                if value.is_truthy() {
                    if let Some(identifiers) =
                        address_values.get_mut("additional_identifiers").and_then(Value::as_object_mut)
                    {
                        identifiers.insert(key_upper, value);
                    }
                }
            } else if value.is_truthy() {
                // The value cannot be saved on the `res.partner` model.
                extra_form_data.insert(key.clone(), value);
            }
        }
    }

    if form_data.contains_key("zipcode") && !form_data.get("zip").is_some_and(Value::is_truthy) {
        address_values.insert("zip".into(), form_data.shift_remove("zipcode").unwrap_or(v!("")));
    }

    let country_id = address_values.get("country_id").cloned().unwrap_or(null);
    let country_sudo = env.model("res.country").browse(country_id.to_i64().into_iter().collect::<Vec<i64>>());
    if ret_value(country_sudo.call("_enforce_city_choice", &[], &Object::new()).await?)?.is_truthy()
        && form_data.get("city_id").is_some_and(Value::is_truthy)
    {
        let city_id = int_or_none(&form_data.get("city_id").cloned().unwrap_or(null))?
            .ok_or_else(|| OdooError::internal("int() argument must be a string or a number"))?;
        let city = env.model("res.city").browse(vec![city_id]);
        if !city.is_empty() {
            address_values.insert("city".into(), city.get("name").await?);
        }
    }

    Ok((address_values, extra_form_data))
}

/// `str.isdigit()` on a `str` (the form values are ASCII digit strings).
fn str_isdigit(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
}

/// `id` of a recordset as the Python `.id` property (`False` on an empty
/// recordset).
fn id_or_false(recs: &Records) -> Value {
    match recs.id() {
        Ok(Id::Db(id)) => Value::from(id),
        _ => Value::Bool(false),
    }
}

/// `_validate_address_values(address_values, partner_sudo, address_type,
/// use_delivery_as_billing, required_fields, **kwargs)`: validate the address
/// values and return the invalid fields, the missing fields, and any error
/// messages.
///
/// :param dict address_values: The address values to validates (mutated like
///     the Python: the refused commercial fields are popped).
/// :param res.partner partner_sudo: The partner whose address values to
///     validate, if any (can be empty).
/// :param str address_type: The type of the address: 'billing' or 'delivery'.
/// :param bool use_delivery_as_billing: Whether the provided address should
///     be used as both the billing and the delivery address.
/// :param str required_fields: The additional required address values, as a
///     comma-separated list of `res.partner` fields.
/// :param dict kwargs: Extra form data, available for overrides and some
///     method calls.
/// :return: The invalid fields, the missing fields, and any error messages.
async fn _validate_address_values(
    req: &Request,
    address_values: &mut Object,
    partner_sudo: &Records,
    address_type: &str,
    use_delivery_as_billing: bool,
    required_fields: &str,
    kwargs: &Object,
) -> OdooResult<(Vec<String>, Vec<String>, Vec<String>)> {
    let env = req.env()?;
    let res_partner = env.model("res.partner");
    // data: values after preprocess
    let mut invalid_fields: Vec<String> = Vec::new();
    let mut missing_fields: Vec<String> = Vec::new();
    let mut error_messages: Vec<String> = Vec::new();
    let current_partner = ret_records(res_partner.call("_get_current_partner", &[], kwargs).await?)?;

    let is_main_contact;
    if !partner_sudo.is_empty() {
        let old_name = partner_sudo.get("name").await?;
        let name_change = address_values.get("name").is_some_and(|name| {
            old_name.is_truthy() && name.to_string() != old_name.as_str().unwrap_or_default().trim()
        });
        let old_country = partner_sudo.recs("country_id").await?;
        let old_country_id = id_or_false(&old_country).to_i64();
        let country_change = address_values.get("country_id").is_some_and(|country_id| {
            !old_country.is_empty()
                && country_id.to_i64().is_some_and(|new| Some(new) != old_country_id)
        });
        let old_email = partner_sudo.get("email").await?;
        let email_change = address_values
            .get("email")
            .is_some_and(|email| old_email.is_truthy() && !email.py_eq(&old_email));

        // Prevent changing the partner country if documents have been issued.
        if country_change
            && !ret_value(partner_sudo.call("_can_edit_country", &[], &Object::new()).await?)?.is_truthy()
        {
            invalid_fields.push("country_id".to_string());
            error_messages.push(
                "Changing your country is not allowed once document(s) have been issued for your \
                 account. Please contact us directly for this operation."
                    .to_string(),
            );
        }

        // Prevent changing the partner name or email if it is an internal user.
        let users_share = partner_sudo.recs("user_ids").await?.mapped("share").await?;
        if (name_change || email_change) && !users_share.iter().all(Value::is_truthy) {
            if name_change {
                invalid_fields.push("name".to_string());
            }
            if email_change {
                invalid_fields.push("email".to_string());
            }
            error_messages.push(
                "If you are ordering for an external person, please place your order via the \
                 backend. If you wish to change your name or email address, please do so in the \
                 account settings or contact your administrator."
                    .to_string(),
            );
        }

        // Prevent changing commercial fields on sub-addresses, as they are
        // expected to match commercial partner values, and would be reset if
        // modified on the commercial partner.
        is_main_contact = current_partner.is_empty()
            || (partner_sudo == &current_partner
                && ret_value(current_partner.call("_is_main_contact", &[], &Object::new()).await?)?
                    .is_truthy());
        let has_confirmed_documents = !current_partner.is_empty()
            && ret_value(current_partner.call("_has_confirmed_documents", &[], &Object::new()).await?)?
                .is_truthy();
        if !is_main_contact || has_confirmed_documents {
            let is_company = partner_sudo
                .recs("commercial_partner_id")
                .await?
                .get("is_company")
                .await?
                .is_truthy();
            let is_current_partner = partner_sudo == &current_partner;
            let get_commercial_field_error_msg = move |field_description: &str| -> String {
                if is_company {
                    format!("The {field_description} is managed on your company account.")
                } else if !is_current_partner {
                    format!("The {field_description} is managed on your main account address.")
                } else {
                    format!(
                        "Changing {field_description} is not allowed once document(s) have been \
                         issued for your account. Please contact us directly for this operation."
                    )
                }
            };

            let commercial_fields = ret_value(
                partner_sudo.call("_commercial_fields", &[], &Object::new()).await?,
            )?;
            let mut commercial_fields: Vec<String> = commercial_fields
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(|name| name.as_str().map(str::to_string))
                .collect();
            // The additional_identifiers field need to be handled separately,
            // as it has multiple values handled differently on the partner.
            commercial_fields.retain(|name| name != "additional_identifiers");
            for commercial_field_name in &commercial_fields {
                if !address_values.contains_key(commercial_field_name) {
                    continue;
                }
                let partner_sudo_field = env.registry().get_model("res.partner")?.get_field(commercial_field_name)?.clone();
                let old_value = partner_sudo.get(commercial_field_name).await?;
                let partner_sudo_value =
                    partner_sudo_field.convert_to_cache(&old_value, partner_sudo, true).await?;
                // Allow to update commercial fields on individual addresses,
                // if not set.
                if is_main_contact && !partner_sudo_value.is_truthy() {
                    continue;
                }
                let new_value = address_values.get(commercial_field_name).cloned().unwrap_or(null);
                if !partner_sudo_value.py_eq(&new_value)
                    && (partner_sudo_value.is_truthy() || new_value.is_truthy())
                {
                    invalid_fields.push(commercial_field_name.clone());
                    let field_description = field_description_string(&partner_sudo_field);
                    error_messages.push(get_commercial_field_error_msg(&field_description));
                } else {
                    address_values.shift_remove(commercial_field_name);
                }
            }

            let identifiers_snapshot: Vec<(String, Value)> = address_values
                .get("additional_identifiers")
                .and_then(Value::as_object)
                .map(|identifiers| {
                    identifiers.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
                })
                .unwrap_or_default();
            for (additional_identifier, value) in identifiers_snapshot {
                let partner_sudo_value = ret_value(
                    partner_sudo
                        .call("_get_additional_identifier", &[Value::from(additional_identifier.as_str())], &Object::new())
                        .await?,
                )?;
                // Allow to update additional identifiers on individual
                // addresses, if not set.
                if is_main_contact && !partner_sudo_value.is_truthy() {
                    continue;
                }
                if !partner_sudo_value.py_eq(&value)
                    && (partner_sudo_value.is_truthy() || value.is_truthy())
                {
                    invalid_fields.push(additional_identifier.clone());
                    error_messages.push(get_commercial_field_error_msg(&additional_identifier));
                } else if let Some(identifiers) =
                    address_values.get_mut("additional_identifiers").and_then(Value::as_object_mut)
                {
                    identifiers.shift_remove(&additional_identifier);
                }
            }

            // Remove the empty additional_identifiers key to avoid resetting
            // all the values
            if address_values.contains_key("additional_identifiers")
                && address_values
                    .get("additional_identifiers")
                    .is_some_and(|identifiers| identifiers.is_empty())
            {
                address_values.shift_remove("additional_identifiers");
            }

            // Company name shouldn't be updated anywhere but the main and
            // company address, even if it's not in the fields returned by
            // _commercial_fields.
            if partner_sudo
                .ne(&ret_records(res_partner.call("_get_current_partner", &[], kwargs).await?)?)
            {
                address_values.shift_remove("parent_name");
            }
        }
    } else {
        // We're creating a new address, it'll only be the main address of
        // public customers
        is_main_contact = current_partner.is_empty();
    }

    // Validate the email.
    if address_values
        .get("email")
        .is_some_and(|email| email.is_truthy())
        && !odoo_tools::mail::single_email_re_is_match(address_values.get("email").and_then(Value::as_str).unwrap_or_default())
    {
        invalid_fields.push("email".to_string());
        error_messages.push("Invalid Email! Please enter a valid email address.".to_string());
    }

    // Validate the VAT number.
    let res_partner_sudo = res_partner.sudo(true);
    let vat = address_values.get("vat").cloned().unwrap_or(null);
    if vat.is_truthy() && has_method(&res_partner_sudo, "_check_vat") && !invalid_fields.contains(&"vat".to_string())
    {
        let mut dummy_values = Object::new();
        for fname in _get_vat_validation_fields() {
            if let Some(value) = address_values.get(*fname) {
                dummy_values.insert(fname.to_string(), value.clone());
            }
        }
        let partner_dummy = res_partner_sudo.new_record(dummy_values, None, None).await?;
        match partner_dummy.call("_check_vat", &[], &Object::new()).await {
            Ok(_) => {}
            // except ValidationError as exception
            Err(e) if matches!(e, OdooError::ValidationError(_)) => {
                invalid_fields.push("vat".to_string());
                error_messages.push(e.args().first().map(Value::to_string).unwrap_or_default());
            }
            Err(e) => return Err(e),
        }
    }

    // Validate additional_identifiers
    let identifiers_snapshot: Vec<(String, Value)> = address_values
        .get("additional_identifiers")
        .and_then(Value::as_object)
        .map(|identifiers| identifiers.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    for (additional_identifier, value) in identifiers_snapshot {
        let validation_vals = ret_object(
            res_partner
                .call(
                    "_validate_identifier",
                    &[Value::from(additional_identifier.as_str()), value.clone()],
                    &Object::new(),
                )
                .await?,
            "_validate_identifier",
        )?;
        if !validation_vals.get("valid").map(Value::is_truthy).unwrap_or(false) {
            invalid_fields.push(additional_identifier.clone());
            let identifier_label = ret_value(
                res_partner
                    .call("_get_identifier_label", &[Value::from(additional_identifier.as_str())], &Object::new())
                    .await?,
            )?
            .to_string();
            let value = validation_vals.get("value").cloned().unwrap_or(null).to_string();
            let example = validation_vals.get("example").and_then(Value::as_str).map(str::to_string);
            error_messages.push(odoo_tools::partner_identifiers::validation_error_message(
                &identifier_label,
                &value,
                example.as_deref(),
            ));
        }
    }

    // Build the set of required fields from the address form's requirements.
    let mut required_field_set: Vec<String> = required_fields
        .split(',')
        .filter(|field| !field.is_empty())
        .map(str::to_string)
        .collect();

    // Complete the set of required fields based on the address type.
    let country_id = address_values.get("country_id").cloned().unwrap_or(null);
    let country = env
        .model("res.country")
        .browse(country_id.to_i64().into_iter().collect::<Vec<i64>>());
    let type_required = ret_value(
        res_partner
            .call(
                "_get_required_address_fields",
                &[Value::from(address_type), id_or_false(&country)],
                &{
                    let mut kwargs = kwargs.clone();
                    kwargs.insert("use_delivery_as_billing".into(), Value::Bool(use_delivery_as_billing));
                    kwargs
                },
            )
            .await?,
    )?;
    required_field_set.extend(
        type_required
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string),
    );
    if (address_type == "billing" || use_delivery_as_billing) && !is_main_contact {
        let commercial_fields = ret_value(
            res_partner_sudo.call("_commercial_fields", &[], &Object::new()).await?,
        )?;
        for fname in commercial_fields.as_slice().unwrap_or_default() {
            let Some(fname) = fname.as_str() else { continue };
            if required_field_set.iter().any(|field| field == fname) && !address_values.contains_key(fname) {
                required_field_set.retain(|field| field != fname);
            }
        }
    }

    let address_fields = ret_value(
        res_partner
            .call("_get_mandatory_address_fields", &[id_or_false(&country)], kwargs)
            .await?,
    )?;
    let address_field_names: Vec<&str> = address_fields
        .as_slice()
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if address_field_names
        .iter()
        .any(|fname| address_values.get(*fname).is_some_and(Value::is_truthy))
    {
        // If the customer provided any address information, they should
        // provide their whole address, even if the address wasn't required
        // (e.g. the order only contains services).
        for fname in address_field_names {
            if !required_field_set.iter().any(|field| field == fname) {
                required_field_set.push(fname.to_string());
            }
        }
    }

    // Verify that no required field has been left empty.
    for field_name in &required_field_set {
        if !address_values.get(field_name).is_some_and(Value::is_truthy) {
            if !missing_fields.contains(field_name) {
                missing_fields.push(field_name.clone());
            }
        }
    }
    if !missing_fields.is_empty() {
        error_messages.push("Some required fields are empty.".to_string());
    }

    Ok((invalid_fields, missing_fields, error_messages))
}

/// `_get_vat_validation_fields()`: the fields the VAT number is validated
/// along (the Python set `{'country_id', 'vat'}`).
fn _get_vat_validation_fields() -> &'static [&'static str] {
    &["country_id", "vat"]
}

/// `_complete_address_values(address_values, address_type,
/// use_delivery_as_billing, **kwargs)`: complete the address values with the
/// request's contextual values.
async fn _complete_address_values(
    req: &Request,
    address_values: &mut Object,
    address_type: &str,
    use_delivery_as_billing: bool,
    kwargs: &Object,
) -> OdooResult<()> {
    let env = req.env()?;
    // address_values['lang'] = request.lang.code
    address_values.insert(
        "lang".into(),
        Value::from(req.best_lang().unwrap_or_else(|| req.default_lang())),
    );
    let partner_sudo = ret_records(
        env.model("res.partner").call("_get_current_partner", &[], kwargs).await?,
    )?;
    address_values.insert("company_id".into(), id_or_false(&partner_sudo.recs("company_id").await?));
    let commercial_partner = partner_sudo.recs("commercial_partner_id").await?;
    if use_delivery_as_billing {
        address_values.insert("type".into(), v!("other"));
    } else if address_type == "billing" {
        address_values.insert("type".into(), v!("invoice"));
    } else if address_type == "delivery" {
        address_values.insert("type".into(), v!("delivery"));
    }

    // Avoid linking the address to the default archived 'Public user' partner.
    if commercial_partner.get("active").await?.is_truthy() {
        address_values.insert("parent_id".into(), id_or_false(&commercial_partner));
    }
    Ok(())
}

/// `_are_same_addresses(address_values, partner)`: whether every new value
/// matches the current value of the partner.
async fn _are_same_addresses(req: &Request, address_values: &Object, partner: &Records) -> OdooResult<bool> {
    let env = req.env()?;
    let res_partner = env.model("res.partner");
    let class = env.registry().get_model("res.partner")?;
    for (key, new_val) in address_values {
        let field = class.get_field(key)?;
        let old = partner.get(key).await?;
        let val = field.convert_to_cache(&old, &res_partner, true).await?;
        if !new_val.py_eq(&val) && (val.is_truthy() || new_val.is_truthy()) {
            // Skip falsy values if unset in values and on record
            return Ok(false);
        }
    }
    Ok(true)
}

/// `_handle_extra_form_data(extra_form_data, address_values)`: handling extra
/// form data that were not processed on the address from (no-op in the
/// portal; the override hook of the other addons).
fn _handle_extra_form_data(_extra_form_data: &Object, _address_values: &Object) {}

/// `portal_address_country_info(country, address_type, **kwargs)` —
/// `/my/address/country_info/<model("res.country"):country>`
/// (`type='jsonrpc'`).
///
/// The `<model(...)>` path converter of the routing map is a `todo!()` in
/// http-routing; the port binds the browsed record id in `args.path`.
async fn portal_address_country_info(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let country_id = args
        .path
        .get("country")
        .and_then(Value::to_i64)
        .ok_or_else(|| OdooError::internal("the country path argument must be a record id"))?;
    let address_type = required_kw(&args.kwargs, "address_type", "portal_address_country_info")?
        .to_string();
    let kwargs = &args.kwargs;

    let env = req.env()?;
    let country = env.model("res.country").browse(vec![country_id]);
    let address_fields = ret_value(country.call("_get_address_fields", &[], &Object::new()).await?)?;
    let required_fields = ret_value(
        env.model("res.partner")
            .call(
                "_get_required_address_fields",
                &[Value::from(address_type.as_str()), Value::from(country_id)],
                kwargs,
            )
            .await?,
    )?;
    let state_data = env
        .model("res.country.state")
        .sudo(true)
        .search_read(
            Some(&v!([v!(["country_id", "=", country_id])])),
            Some(vec!["id".to_string(), "name".to_string(), "code".to_string()]),
            0,
            None,
            None,
            Object::new(),
        )
        .await?;
    let mut cities_data = Value::from(Vec::<Value>::new());
    let city_id_required = required_fields
        .as_slice()
        .unwrap_or_default()
        .iter()
        .any(|field| field.as_str() == Some("city_id"));
    if city_id_required && !country.get("state_required").await?.is_truthy() {
        // If country enforces states, cities will be fetched through the
        // state_info route depending on the chosen state.
        cities_data = ret_value(country.call("_get_cities_data", &[], &Object::new()).await?)?;
    }

    let phone_code_value = country.get("phone_code").await?;
    let zip_before_city = ret_value(
        country
            .call("_is_zip_before_city", &[], &vals! {"default_address_fields": address_fields.clone()})
            .await?,
    )?;
    let result = v!({
        "address_fields": address_fields,
        "required_fields": required_fields,
        "zip_before_city": zip_before_city,
        "selection": v!({
            "state_id": state_data,
            "city_id": cities_data,
        }),
        "phone_code": if phone_code_value.py_eq(&Value::Int(0)) {
            Value::from(String::new())
        } else {
            Value::from(format!("+{}", phone_code_value.to_string()))
        },
        "vat_label": ret_value(country.call("_get_vat_label", &[], &Object::new()).await?)?,
    });
    req.make_json_response(&result, Default::default(), None, 200).await
}

/// `portal_address_state_info(country_id, state_id=False, **kw)` —
/// `/my/address/state_info/` (`type='jsonrpc'`): return the cities of the
/// selected state, or all cities of the country when no state is provided.
async fn portal_address_state_info(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let country_id = required_kw(&args.kwargs, "country_id", "portal_address_state_info")?
        .to_i64()
        .ok_or_else(|| OdooError::internal("country_id must be an integer"))?;
    let state_id = args.kwargs.get("state_id").cloned().unwrap_or(Value::Bool(false));
    let env = req.env()?;
    let country_sudo = env.model("res.country").browse(vec![country_id]).sudo(true);
    if ret_value(country_sudo.call("_enforce_city_choice", &[], &Object::new()).await?)?.is_truthy() {
        let cities = ret_value(
            country_sudo
                .call("_get_cities_data", &[], &vals! {"state_id": state_id})
                .await?,
        )?;
        return req.make_json_response(&v!({"cities": cities}), Default::default(), None, 200).await;
    }
    req.make_json_response(&v!({}), Default::default(), None, 200).await
}

/// `address_archive(self, partner_id)` — `/my/address/archive`
/// (`type='jsonrpc'`, `methods=['POST']`).
async fn address_archive(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let partner_id = required_kw(&args.kwargs, "partner_id", "address_archive")?
        .to_i64()
        .ok_or_else(|| OdooError::internal("partner_id must be an integer"))?;
    let env = req.env()?;
    let address_sudo = env.model("res.partner").sudo(true).browse(vec![partner_id]).exists().await?;
    if address_sudo.is_empty()
        || !ret_value(
            address_sudo
                .call("_can_be_edited_by_current_customer", &[], &Object::new())
                .await?,
        )?
        .is_truthy()
    {
        return Err(OdooError::access(
            "403 Forbidden: You don't have the permission to access the requested resource.",
        ));
    }

    if address_sudo == env.user().recs("partner_id").await? {
        return Err(OdooError::user("You cannot archive your main address"));
    }

    address_sudo.call("action_archive", &[], &Object::new()).await?;
    req.make_json_response(&null, Default::default(), None, 200).await
}

//
// Security
//

/// `security(self, **post)` — `/my/security` (`methods=['GET', 'POST']`).
async fn security(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let post = &args.kwargs;
    let mut values = _prepare_portal_layout_values(req).await?;
    // values['get_error'] = get_error — the template helper callable cannot
    // cross the `Value` render context (see the status file).
    values.insert(
        "allow_api_keys".into(),
        ret_value(
            req.env()?
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_bool", &[v!("portal.allow_api_keys")], &Object::new())
                .await?,
        )?,
    );
    values.insert("open_deactivate_modal".into(), Value::Bool(false));

    if req.method().as_str() == "POST" {
        // values.update(self._update_password(post['old'].strip(), ...))
        let old = required_kw(post, "old", "security")?.as_str().unwrap_or_default().trim().to_string();
        let new1 = required_kw(post, "new1", "security")?.as_str().unwrap_or_default().trim().to_string();
        let new2 = required_kw(post, "new2", "security")?.as_str().unwrap_or_default().trim().to_string();
        for (key, value) in _update_password(req, &old, &new1, &new2).await? {
            values.insert(key, value);
        }
    }

    let mut response = render_template(req, "portal.portal_my_security", Some(values)).await?;
    set_header(&mut response, "X-Frame-Options", "SAMEORIGIN")?;
    set_header(&mut response, "Content-Security-Policy", "frame-ancestors 'self'")?;
    Ok(response)
}

/// `_update_password(old, new1, new2)`: the password change of the security
/// page, as the `{errors|success}` dict the template reads.
async fn _update_password(req: &Request, old: &str, new1: &str, new2: &str) -> OdooResult<Object> {
    for (key, value) in [("old", old), ("new1", new1), ("new2", new2)] {
        if value.is_empty() {
            return Ok(password_error(key, "You cannot leave any password empty."));
        }
    }

    if new1 != new2 {
        return Ok(password_error(
            "new2",
            "The new password and its confirmation must be identical.",
        ));
    }

    let env = req.env()?;
    match env
        .model("res.users")
        .call("change_password", &[Value::from(old), Value::from(new1)], &Object::new())
        .await
    {
        Ok(_) => {}
        // except AccessDenied as e
        Err(e) if matches!(e, OdooError::AccessDenied(_)) => {
            let msg = if e.args() == OdooError::access_denied().args() {
                "The old password you provided is incorrect, your password was not changed."
                    .to_string()
            } else {
                e.args().first().map(Value::to_string).unwrap_or_default()
            };
            return Ok(password_error("old", &msg));
        }
        // except UserError as e
        Err(e) if e.is_user_error() => {
            return Ok(password_error_str(&e.to_string()));
        }
        Err(e) => return Err(e),
    }

    // update session token so the user does not get logged out (cache cleared
    // by passwd change)
    let new_token = ret_value(
        env.user()
            .call("_compute_session_token", &[Value::from(req.session().sid())], &Object::new())
            .await?,
    )?;
    let mut session = req.session();
    session.set_session_token(new_token);
    req.set_session(session);

    Ok(vals! {"success": vals! {"password": true}})
}

/// `{'errors': {'password': {key: message}}}` of `_update_password`.
fn password_error(key: &str, message: &str) -> Object {
    let mut password = Object::new();
    password.insert(key.to_string(), Value::from(message));
    let mut errors = Object::new();
    errors.insert("password".into(), Value::Object(password));
    let mut result = Object::new();
    result.insert("errors".into(), Value::Object(errors));
    result
}

/// `{'errors': {'password': str(e)}}` of `_update_password`.
fn password_error_str(message: &str) -> Object {
    let mut errors = Object::new();
    errors.insert("password".into(), Value::from(message));
    let mut result = Object::new();
    result.insert("errors".into(), Value::Object(errors));
    result
}

/// `deactivate_account(self, validation, password, **post)` —
/// `/my/deactivate_account` (`methods=['POST']`).
async fn deactivate_account(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let validation = required_kw(&args.kwargs, "validation", "deactivate_account")?.to_string();
    let password = required_kw(&args.kwargs, "password", "deactivate_account")?.to_string();
    // `**post`: the remaining form data (the bound validation/password leave it)
    let mut post = args.kwargs.clone();
    post.shift_remove("validation");
    post.shift_remove("password");
    let env = req.env()?;
    let mut values = _prepare_portal_layout_values(req).await?;
    values.insert("open_deactivate_modal".into(), Value::Bool(true));
    let credential = vals! {
        "login": env.user().get("login").await?,
        "password": Value::from(password.as_str()),
        "type": "password",
    };

    let user_login = env.user().get("login").await?.to_string();
    if validation != user_login {
        values.insert("errors".into(), v!({"deactivate": "validation"}));
    } else {
        let attempt: OdooResult<()> = async {
            env.model("res.users")
                .call(
                    "_check_credentials",
                    &[Value::Object(credential.clone()), v!({"interactive": true})],
                    &Object::new(),
                )
                .await?;
            env.user()
                .sudo(true)
                .call("_deactivate_portal_user", &[], &post)
                .await?;
            let mut session = req.session();
            odoo_http::session::logout(&mut session, false).await?;
            req.set_session(session);
            Ok(())
        }
        .await;
        match attempt {
            Ok(()) => {
                return req
                    .redirect(
                        &format!(
                            "/web/login?message={}",
                            urls::url_quote("Account deleted!", "/")
                        ),
                        303,
                        true,
                    )
                    .await;
            }
            // except AccessDenied
            Err(OdooError::AccessDenied(_)) => {
                values.insert("errors".into(), v!({"deactivate": "password"}));
            }
            // except UserError as e
            Err(e) if e.is_user_error() => {
                values.insert("errors".into(), v!({"deactivate": v!({"other": e.to_string()})}));
            }
            Err(e) => return Err(e),
        }
    }

    let mut response = render_template(req, "portal.portal_my_security", Some(values)).await?;
    set_header(&mut response, "X-Frame-Options", "SAMEORIGIN")?;
    set_header(&mut response, "Content-Security-Policy", "frame-ancestors 'self'")?;
    Ok(response)
}

/// `attachment_remove(self, attachment_id, access_token=None)` —
/// `/portal/attachment/remove` (`type='jsonrpc'`): remove the given
/// `attachment_id`, only if it is in a "pending" state.
///
/// The user must have access right on the attachment or provide a valid
/// `access_token`.
async fn attachment_remove(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let attachment_id = required_kw(&args.kwargs, "attachment_id", "attachment_remove")?
        .to_i64()
        .ok_or_else(|| OdooError::internal("attachment_id must be an integer"))?;
    let access_token = args.kwargs.get("access_token").cloned().unwrap_or(null);

    let attachment_sudo = match _document_check_access(req, "ir.attachment", attachment_id, Some(&access_token)).await {
        Ok(attachment_sudo) => attachment_sudo,
        // except (AccessError, MissingError) as e
        Err(OdooError::AccessError(_)) | Err(OdooError::MissingError(_)) => {
            return Err(OdooError::user(
                "The attachment does not exist or you do not have the rights to access it.",
            ));
        }
        Err(e) => return Err(e),
    };

    if attachment_sudo.get("res_model").await?.as_str() != Some("mail.compose.message")
        || !attachment_sudo.get("res_id").await?.py_eq(&Value::Int(0))
    {
        let name = attachment_sudo.get("name").await?.to_string();
        return Err(OdooError::user(format!(
            "The attachment {name} cannot be removed because it is not in a pending state."
        )));
    }

    let linked = attachment_sudo
        .env()
        .model("mail.message")
        .search_count(&v!([v!(["attachment_ids", "in", attachment_sudo.int_ids()?])]), Some(1))
        .await?;
    if linked != 0 {
        let name = attachment_sudo.get("name").await?.to_string();
        return Err(OdooError::user(format!(
            "The attachment {name} cannot be removed because it is linked to a message."
        )));
    }

    attachment_sudo.unlink().await?;
    req.make_json_response(&v!(true), Default::default(), None, 200).await
}

//
// Business Methods
//

/// `_document_check_access(model_name, document_id, access_token=None)`:
/// check if current user is allowed to access the specified record.
///
/// :param str model_name: model of the requested record
/// :param int document_id: id of the requested record
/// :param str access_token: record token to check if user isn't allowed to
///     read requested record
/// :return: expected record, SUDOED, with SUPERUSER context
/// :raise MissingError: record not found in database, might have been deleted
/// :raise AccessError: current user isn't allowed to read requested document
///     (and no valid token was given)
async fn _document_check_access(
    req: &Request,
    model_name: &str,
    document_id: i64,
    access_token: Option<&Value>,
) -> OdooResult<Records> {
    let env = req.env()?;
    let document = env.model(model_name).browse(vec![document_id]);
    let document_sudo = document
        .with_env(env.derived(Some(odoo::init::SUPERUSER_ID), None, None)?)
        .exists()
        .await?;
    if document_sudo.is_empty() {
        return Err(OdooError::missing("This document does not exist."));
    }
    let check: OdooResult<()> = document.check_access("read").await;
    if let Err(e) = check {
        // except AccessError:
        if !matches!(e, OdooError::AccessError(_)) {
            return Err(e);
        }
        let stored = document_sudo.get("access_token").await?;
        let provided = access_token.map(Value::to_string).unwrap_or_default();
        if provided.is_empty()
            || !stored.is_truthy()
            || !consteq_str(stored.as_str().unwrap_or_default(), &provided)
        {
            return Err(e);
        }
    }
    Ok(document_sudo)
}

/// `_get_page_view_values(document, access_token, values, session_history,
/// no_breadcrumbs, **kwargs)`: include necessary values for portal chatter &
/// pager setup (see template portal.message_thread).
///
/// :param document: record to display on portal
/// :param str access_token: provided document access token
/// :param dict values: base dict of values where chatter rendering values
///     should be added
/// :param str session_history: key used to store latest records browsed on
///     the portal in the session
/// :param bool no_breadcrumbs:
/// :return: updated values
async fn _get_page_view_values(
    req: &Request,
    document: &Records,
    access_token: Option<&Value>,
    mut values: Object,
    session_history: &str,
    no_breadcrumbs: bool,
    kwargs: &Object,
) -> OdooResult<Object> {
    values.insert("object".into(), Value::from_vec(document.int_ids()?));

    if let Some(access_token) = access_token.filter(|token| token.is_truthy()) {
        // if no_breadcrumbs = False -> force breadcrumbs even if access_token
        // to `invite` users to register if they click on it
        values.insert("no_breadcrumbs".into(), Value::Bool(no_breadcrumbs));
        values.insert("access_token".into(), access_token.clone());
        values.insert("token".into(), access_token.clone()); // for portal chatter
    }

    // Those are used notably whenever the payment form is implied in the portal.
    for key in ["error", "warning", "success"] {
        if let Some(value) = kwargs.get(key).filter(|value| value.is_truthy()) {
            values.insert(key.to_string(), value.clone());
        }
    }
    // Email token for posting messages in portal view with identified author
    if let Some(pid) = kwargs.get("pid").filter(|pid| pid.is_truthy()) {
        values.insert("pid".into(), pid.clone());
    }
    if let Some(hash) = kwargs.get("hash").filter(|hash| hash.is_truthy()) {
        values.insert("hash".into(), hash.clone());
    }

    let history: Vec<i64> = req
        .session()
        .get(session_history)
        .and_then(Value::as_slice)
        .map(|history| history.iter().filter_map(Value::to_i64).collect())
        .unwrap_or_default();
    for (key, value) in get_records_pager(&history, document).await? {
        values.insert(key, value);
    }

    Ok(values)
}

/// `_show_report(model, report_type, report_ref, download=False)`: render a
/// report of the portal document and answer with its bytes.
pub async fn _show_report(
    req: &Request,
    model: &Records,
    report_type: &str,
    report_ref: &str,
    download: bool,
) -> OdooResult<Response> {
    if !matches!(report_type, "html" | "pdf" | "text") {
        return Err(OdooError::user(format!("Invalid report type: {report_type}")));
    }

    let env = req.env()?;
    let mut report_action = env.model("ir.actions.report").sudo(true);

    if has_field(model, "company_id") {
        let company = model.recs("company_id").await?;
        if company.len() > 1 {
            return Err(OdooError::user("Multi company reports are not supported."));
        }
        // ReportAction.with_company(model.company_id) — the port expresses
        // with_company as the allowed_company_ids context (see the status file)
        let company_ids = company.int_ids()?;
        report_action = report_action.with_context(vals! {"allowed_company_ids": company_ids});
    }

    let report_value = ret_value(
        report_action
            .call(
                &format!("_render_qweb_{report_type}"),
                &[Value::from(report_ref), Value::from_vec(model.int_ids()?)],
                &vals! {"data": v!({"report_type": report_type})},
            )
            .await?,
    )?;
    let report_rows = report_value.as_slice().map(<[Value]>::to_vec).unwrap_or_else(|| vec![report_value.clone()]);
    let report = report_rows
        .first()
        .ok_or_else(|| OdooError::internal("_render_qweb_* returned an empty list"))?;
    let report_bytes: Vec<u8> = match report {
        Value::Binary(bytes) => bytes.clone(),
        Value::Str(text) => text.as_bytes().to_vec(),
        other => {
            return Err(OdooError::internal(format!(
                "unsupported report body: {}",
                other.type_name()
            )))
        }
    };
    let headers = _get_http_headers(model, report_type, &report_bytes, download).await?;
    let (_, mut header_map, _) = Response::new(ResponseBody::Empty).into_parts();
    for (name, value) in headers {
        let value = value
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid header {name}: {e}")))?;
        header_map.insert(name, value);
    }
    req.make_response(report_bytes, header_map, None, 200).await
}

/// `_get_http_headers(model, report_type, report, download)`: the response
/// headers of a portal report (the Content-Length of the Python dict becomes
/// the header string here; the names are `'static` for the header map).
pub async fn _get_http_headers(
    model: &Records,
    report_type: &str,
    report: &[u8],
    download: bool,
) -> OdooResult<Vec<(&'static str, String)>> {
    let mut headers = vec![
        (
            "Content-Type",
            if report_type == "pdf" { "application/pdf" } else { "text/html" }.to_string(),
        ),
        ("Content-Length", report.len().to_string()),
    ];
    if report_type == "pdf" {
        // filename = "%s.pdf" % (re.sub(r'\W+', '_', model._get_report_base_filename()))
        let base = ret_value(model.call("_get_report_base_filename", &[], &Object::new()).await?)?.to_string();
        let filename = format!("{}.pdf", NON_WORD_PLUS.replace_all(&base, "_"));
        let disposition = content_disposition(&filename, if download { "attachment" } else { "inline" })?;
        headers.push(("Content-Disposition", disposition));
    }
    Ok(headers)
}

/// The routes of portal.py, in declaration order.
pub fn defs() -> Vec<Route> {
    vec![
        // @route(['/my/counters'], type='jsonrpc', auth="user", website=True, readonly=True)
        Route {
            path: "/my/counters",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(counters),
        },
        // @route(['/my', '/my/home'], type='http', auth="user", website=True,
        //        list_as_website_content=_lt("User Dashboard"))
        Route {
            path: "/my",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true, "list_as_website_content": "User Dashboard"},
            handler: http_handler!(home),
        },
        Route {
            path: "/my/home",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true, "list_as_website_content": "User Dashboard"},
            handler: http_handler!(home),
        },
        // @route(['/my/account'], type='http', auth='user', website=True)
        Route {
            path: "/my/account",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(account),
        },
        // @route('/my/addresses', type='http', auth='user', readonly=True, website=True)
        Route {
            path: "/my/addresses",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(my_addresses),
        },
        // @route('/my/address', type='http', methods=['GET'], auth='user', website=True,
        //        sitemap=False, readonly=True)
        Route {
            path: "/my/address",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: vals! {"website": true, "sitemap": false},
            handler: http_handler!(portal_address),
        },
        // @route('/my/address/submit', type='http', methods=['POST'], auth='user',
        //        website=True, sitemap=False)
        Route {
            path: "/my/address/submit",
            methods: &["POST"],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true, "sitemap": false},
            handler: http_handler!(portal_address_submit),
        },
        // @http.route('/my/profile/save', type='jsonrpc', auth='user', methods=['POST'],
        //             website=True)
        Route {
            path: "/my/profile/save",
            methods: &["POST"],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(save_edited_profile),
        },
        // @route('/my/address/country_info/<model("res.country"):country>', type='jsonrpc',
        //        auth='public', methods=['POST'], website=True, readonly=True)
        Route {
            path: "/my/address/country_info/<model(\"res.country\"):country>",
            methods: &["POST"],
            type_: RouteType::JsonRpc,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(portal_address_country_info),
        },
        // @route('/my/address/state_info/', type='jsonrpc', auth='public', methods=['POST'],
        //        website=True, readonly=True)
        Route {
            path: "/my/address/state_info/",
            methods: &["POST"],
            type_: RouteType::JsonRpc,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(portal_address_state_info),
        },
        // @route('/my/address/archive', type='jsonrpc', auth='user', website=True,
        //        methods=['POST'])
        Route {
            path: "/my/address/archive",
            methods: &["POST"],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(address_archive),
        },
        // @route('/my/security', type='http', auth='user', website=True, methods=['GET', 'POST'])
        Route {
            path: "/my/security",
            methods: &["GET", "POST"],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(security),
        },
        // @route('/my/deactivate_account', type='http', auth='user', website=True,
        //        methods=['POST'])
        Route {
            path: "/my/deactivate_account",
            methods: &["POST"],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(deactivate_account),
        },
        // @http.route('/portal/attachment/remove', type='jsonrpc', auth='public')
        Route {
            path: "/portal/attachment/remove",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(attachment_remove),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pager`: the shapes of the Python docstring examples and the page-list
    /// edges.
    #[test]
    fn test_pager() {
        // a single page: page_list empty-range pages 1..=1
        let result = pager("/my", 10, &v!(1), 30, 5, None);
        assert_eq!(result.get("page_count"), Some(&Value::Int(1)));
        assert_eq!(result.get("offset"), Some(&Value::Int(0)));
        let page = result.get("page").unwrap();
        assert_eq!(page.get("url").and_then(Value::as_str), Some("/my"));
        assert_eq!(page.get("num"), Some(&Value::Int(1)));
        let pages = result.get("pages").and_then(Value::as_slice).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].get("is_current"), Some(&Value::Bool(true)));

        // three pages, on page 2: the url carries /page/2
        let result = pager("/my", 80, &v!(2), 30, 5, None);
        assert_eq!(result.get("page_count"), Some(&Value::Int(3)));
        assert_eq!(result.get("offset"), Some(&Value::Int(30)));
        let pages = result.get("pages").and_then(Value::as_slice).unwrap();
        assert_eq!(pages.len(), 3);
        assert_eq!(pages[1].get("url").and_then(Value::as_str), Some("/my/page/2"));
        assert_eq!(pages[1].get("is_current"), Some(&Value::Bool(true)));
        assert_eq!(pages[0].get("is_current"), Some(&Value::Bool(false)));
        assert_eq!(
            result.get("page_previous").and_then(|p| p.get("num")),
            Some(&Value::Int(1))
        );
        assert_eq!(result.get("page_next").and_then(|p| p.get("num")), Some(&Value::Int(3)));

        // url_args are appended to every page url
        let url_args = v!({"token": "abc"});
        let url_args = url_args.as_object().unwrap();
        let result = pager("/my", 80, &v!(1), 30, 5, Some(url_args));
        assert_eq!(
            result.get("page").and_then(|p| p.get("url")).and_then(Value::as_str),
            Some("/my?token=abc")
        );
        assert_eq!(
            result.get("page_next").and_then(|p| p.get("url")).and_then(Value::as_str),
            Some("/my/page/2?token=abc")
        );

        // a non-digit page falls back on page 1
        let result = pager("/my", 80, &v!("abc"), 30, 5, None);
        assert_eq!(result.get("page").and_then(|p| p.get("num")), Some(&Value::Int(1)));
        assert_eq!(result.get("offset"), Some(&Value::Int(0)));

        // 7 pages, on page 4 (middle): ellipses around
        let result = pager("/my", 200, &v!(4), 30, 5, None);
        let nums: Vec<Value> = result
            .get("pages")
            .and_then(Value::as_slice)
            .unwrap()
            .iter()
            .map(|p| p.get("num").cloned().unwrap_or(null))
            .collect();
        assert_eq!(Value::Array(nums), v!([1, "…", 3, 4, 5, "…", 7]));

        // 7 pages, on page 1: the head window
        let result = pager("/my", 200, &v!(1), 30, 5, None);
        let nums: Vec<Value> = result
            .get("pages")
            .and_then(Value::as_slice)
            .unwrap()
            .iter()
            .map(|p| p.get("num").cloned().unwrap_or(null))
            .collect();
        assert_eq!(Value::Array(nums), v!([1, 2, 3, 4, "…", 7]));

        // 7 pages, on the last page: the tail window, and the "…" entries
        // carry no url
        let result = pager("/my", 200, &v!(7), 30, 5, None);
        let pages = result.get("pages").and_then(Value::as_slice).unwrap();
        let nums: Vec<Value> = pages.iter().map(|p| p.get("num").cloned().unwrap_or(null)).collect();
        assert_eq!(Value::Array(nums), v!([1, "…", 4, 5, 6, 7]));
        assert_eq!(pages[1].get("url"), Some(&null));
        assert_eq!(result.get("page_last").and_then(|p| p.get("num")), Some(&Value::Int(7)));
    }

    /// `get_error`: the recursive dereference of the error dict.
    #[test]
    fn test_get_error() {
        let e = v!({"password": v!({"old": "wrong"})});
        assert_eq!(get_error(&e, "password.old").as_deref(), Some("wrong"));
        // a path through a non-dict
        assert_eq!(get_error(&e, "password.old.x"), None);
        // the final value is not a str
        assert_eq!(get_error(&v!({"password": v!({"old": 3})}), "password.old"), None);
        // a missing key
        assert_eq!(get_error(&e, "password.new"), None);
        // an empty path: the value itself when a str
        assert_eq!(get_error(&v!("boom"), "").as_deref(), Some("boom"));
        assert_eq!(get_error(&e, ""), None);
    }

    /// `_build_url_w_params`: the docstring examples.
    #[test]
    fn test_build_url_w_params() {
        let query_params = v!({"foo": "bar2", "alice": "bob"});
        let query_params = query_params.as_object().unwrap();
        // * if remove duplicates: result = '/my?foo=bar2&error=pay&alice=bob'
        assert_eq!(
            _build_url_w_params("/my?foo=bar&error=pay", query_params, true),
            "/my?foo=bar2&error=pay&alice=bob"
        );
        // * else: the duplicate `foo` entries survive the update (the
        // docstring's example order does not correspond to any
        // multidict-update semantics; the update appends, like the werkzeug
        // `MultiDict.update`)
        assert_eq!(
            _build_url_w_params("/my?foo=bar&error=pay", query_params, false),
            "/my?foo=bar&error=pay&foo=bar2&alice=bob"
        );
        // a path without query string
        assert_eq!(
            _build_url_w_params("/my/home", query_params, true),
            "/my/home?foo=bar2&alice=bob"
        );
    }

    /// `str_isdigit`, the `value.isdigit()` of `_parse_form_data`.
    #[test]
    fn test_str_isdigit() {
        assert!(str_isdigit("42"));
        assert!(!str_isdigit("42a"));
        assert!(!str_isdigit(""));
        assert!(!str_isdigit("-3"));
    }

    /// The routes of `defs()`, one `Route` per Python `@route` (two paths for
    /// `/my`), in declaration order.
    #[test]
    fn test_defs_route_table() {
        let routes = defs();
        let expected: &[(&str, &[&str], RouteType, Auth, bool)] = &[
            ("/my/counters", &[], RouteType::JsonRpc, Auth::User, true),
            ("/my", &[], RouteType::Http, Auth::User, false),
            ("/my/home", &[], RouteType::Http, Auth::User, false),
            ("/my/account", &[], RouteType::Http, Auth::User, false),
            ("/my/addresses", &[], RouteType::Http, Auth::User, true),
            ("/my/address", &["GET"], RouteType::Http, Auth::User, true),
            ("/my/address/submit", &["POST"], RouteType::Http, Auth::User, false),
            ("/my/profile/save", &["POST"], RouteType::JsonRpc, Auth::User, false),
            (
                "/my/address/country_info/<model(\"res.country\"):country>",
                &["POST"],
                RouteType::JsonRpc,
                Auth::Public,
                true,
            ),
            ("/my/address/state_info/", &["POST"], RouteType::JsonRpc, Auth::Public, true),
            ("/my/address/archive", &["POST"], RouteType::JsonRpc, Auth::User, false),
            ("/my/security", &["GET", "POST"], RouteType::Http, Auth::User, false),
            ("/my/deactivate_account", &["POST"], RouteType::Http, Auth::User, false),
            ("/portal/attachment/remove", &[], RouteType::JsonRpc, Auth::Public, false),
        ];
        assert_eq!(routes.len(), expected.len(), "{:?}", routes.iter().map(|r| r.path).collect::<Vec<_>>());
        for (route, (path, methods, type_, auth, readonly)) in routes.iter().zip(expected) {
            assert_eq!(route.path, *path, "path out of order");
            assert_eq!(route.methods, *methods, "methods of {path}");
            assert_eq!(route.type_, *type_, "type of {path}");
            assert_eq!(route.auth, *auth, "auth of {path}");
            match route.readonly {
                Readonly::Fixed(value) => assert_eq!(value, *readonly, "readonly of {path}"),
                Readonly::Dynamic(_) => panic!("readonly of {path} must be fixed"),
            }
        }
        // the website routing of every /my route (the attachment route has none)
        for route in &routes {
            let website = route.routing.get("website").map(Value::is_truthy);
            if route.path == "/portal/attachment/remove" {
                assert_eq!(website, None, "website of {}", route.path);
            } else {
                assert_eq!(website, Some(true), "website of {}", route.path);
            }
        }
        // `/my` carries the lazy translation as its English source string
        assert_eq!(
            routes.iter().find(|r| r.path == "/my").unwrap().routing.get("list_as_website_content"),
            Some(&v!("User Dashboard")),
        );
        // `/my/address` carries sitemap=False
        assert_eq!(
            routes.iter().find(|r| r.path == "/my/address").unwrap().routing.get("sitemap"),
            Some(&Value::Bool(false)),
        );
    }

    /// `required_kw`: the `TypeError`-like error for a missing parameter.
    #[test]
    fn test_required_arguments() {
        let params = v!({"counters": v!({"discuss_count": "alert"})});
        let params = params.as_object().unwrap();
        assert!(required_kw(params, "counters", "counters").is_ok());
        let error = required_kw(params, "user_id", "save_edited_profile").unwrap_err();
        assert!(
            error.to_string().contains("missing 1 required positional argument"),
            "{error}"
        );
    }

    /// `int_or_none`: the `partner_id and int(partner_id)` binding of the
    /// address routes.
    #[test]
    fn test_int_or_none() {
        assert_eq!(int_or_none(&null).unwrap(), None);
        assert_eq!(int_or_none(&Value::Bool(false)).unwrap(), None);
        assert_eq!(int_or_none(&v!(3)).unwrap(), Some(3));
        assert_eq!(int_or_none(&v!("12")).unwrap(), Some(12));
        assert!(int_or_none(&v!("abc")).is_err());
        assert!(int_or_none(&v!("")).is_err());
    }

    /// `value_isdigit`, the `str(page).isdigit()` of `pager`.
    #[test]
    fn test_value_isdigit() {
        assert!(value_isdigit(&v!("12")));
        assert!(!value_isdigit(&v!(12.5)));
        assert!(!value_isdigit(&null));
    }
}
