//! Port of `odoo/addons/account/controllers/portal.py` (unit
//! account-ctl-download_docs).
//!
//! `PortalAccount` extends `portal.CustomerPortal`: the `@route` methods
//! become the routes of [`defs()`] plus one handler per method
//! (docs/HTTP_DESIGN.md §3); the overrides of the parent's helper methods
//! (`_prepare_portal_counter_values`, `_prepare_my_account_rendering_values`,
//! `_prepare_address_form_values`, `_validate_address_values`) and the bare
//! `@http.route()` re-registration of `portal_address_country_info` keep the
//! same names here, with the `super()` calls into the `portal` addon kept as
//! `todo!()`s for the integrator (the parent controller is not ported yet).

// The bodies deferred to the integrator (`todo!()` at the portal-addon helper
// calls) leave the statements that follow them unreachable; those statements
// are kept, so the integrator only replaces the `todo!`s.
#![allow(unreachable_code)]

use std::sync::Arc;

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Handler, Readonly, Route, RouteArgs, RouteType};
use odoo_orm::domains::Domain;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::identifiers::Id;
use odoo_orm::records::Records;
use odoo_tools::mail::{email_normalize, email_normalize_all};
use odoo_tools::misc::hash::verify_hash_signed;

use super::{
    call_recs, call_value, ids_value, jsonrpc_result, make_response_with_headers, merged_params,
    missing_argument, recs_of_value, render_template, ret_value, ITEMS_PER_PAGE,
};

/// The `_items_per_page` of the parent `CustomerPortal`.
const _ITEMS_PER_PAGE: i64 = ITEMS_PER_PAGE;

// ---------------------------------------------------------------------------
// The counter values of the portal badges (`/my/counters`)
// ---------------------------------------------------------------------------

/// `_prepare_portal_counter_values(counter)`: return the values needed to
/// compute the record count of the given badge counter in portal — the model
/// name on which to execute the search_count, the record domain, and the
/// access level required as a string (as a `[model, domain, access]` value;
/// the parent returns `[False, False, False]`).
pub async fn _prepare_portal_counter_values(env: &odoo_orm::environments::Environment, counter: &str) -> OdooResult<Value> {
    match counter {
        "overdue_invoice_count" => Ok(v!(["account.move", _get_overdue_invoices_domain(env, None).await?, "read"])),
        "invoice_count" => Ok(v!([
            "account.move",
            super::domain_value(&_get_invoices_domain(Some("out"))?),
            "read",
        ])),
        "bill_count" => Ok(v!([
            "account.move",
            super::domain_value(&_get_invoices_domain(Some("in"))?),
            "read",
        ])),
        _ => {
            let _ = env;
            todo!("TODO(port): portal.py:26 uses portal.CustomerPortal._prepare_portal_counter_values (addon portal)")
        }
    }
}

// ------------------------------------------------------------
// My Invoices
// ------------------------------------------------------------

/// `_invoice_get_page_view_values(invoice, access_token, **kwargs)`: the page
/// view values of the invoice detail page (the parent adds the chatter &
/// pager values).
pub async fn _invoice_get_page_view_values(
    invoice: &Records,
    access_token: Option<&str>,
    kwargs: &Object,
) -> OdooResult<Object> {
    // custom_amount = None
    // if kwargs.get('amount'):
    //     custom_amount = float(kwargs['amount'])
    let custom_amount = kwargs
        .get("amount")
        .filter(|value| value.is_truthy())
        .and_then(Value::to_f64);
    let extra = call_value(
        invoice
            .call(
                "_get_invoice_portal_extra_values",
                &[],
                &vals! {"custom_amount": match custom_amount {
                    Some(amount) => Value::from(amount),
                    None => Value::Null,
                }},
            )
            .await?,
    );
    let mut values = Object::new();
    values.insert("page_name".into(), v!("invoice"));
    for (key, value) in extra.as_object().map(|o| o.iter()).unwrap_or_default() {
        values.insert(key.clone(), value.clone());
    }
    // return self._get_page_view_values(invoice, access_token, values,
    //     'my_invoices_history', False, **kwargs)
    let _ = (&values, invoice, access_token, kwargs);
    todo!("TODO(port): portal.py:40 uses portal.CustomerPortal._get_page_view_values (addon portal)")
}

/// `_get_invoices_domain(m_type=None)`: the domain of the customer/vendor
/// documents of the portal lists.
pub fn _get_invoices_domain(m_type: Option<&str>) -> OdooResult<Domain> {
    // Domain('state', 'not in', ('cancel', 'draft'))
    //     & Domain('move_type', 'in', move_type)
    let state = Domain::leaf(&v!("state"), &v!("not in"), &v!(["cancel", "draft"]))?;
    let move_type = match m_type {
        // move_type = [m_type+move for move in ('_invoice', '_refund', '_receipt')]
        Some(m_type @ ("in" | "out")) => Value::from_vec(
            ["_invoice", "_refund", "_receipt"]
                .iter()
                .map(|suffix| Value::from(format!("{m_type}{suffix}"))),
        ),
        _ => v!(["out_invoice", "out_refund", "in_invoice", "in_refund", "out_receipt", "in_receipt"]),
    };
    Ok(state.and_(Domain::leaf(&v!("move_type"), &v!("in"), &move_type)?))
}

/// `_get_overdue_invoices_domain(partner_id=None)`: the domain of the
/// overdue customer invoices (`fields.Date.context_today(request.env.user)`
/// is the today of the user's timezone).
pub async fn _get_overdue_invoices_domain(
    env: &odoo_orm::environments::Environment,
    partner_id: Option<i64>,
) -> OdooResult<Value> {
    let user = env.user();
    let today = date_context_today(&user, None).await?;
    // ('partner_id', '=', partner_id or request.env.user.partner_id.id)
    let partner_id = match partner_id.filter(|id| *id != 0) {
        Some(id) => id,
        None => user.recs("partner_id").await?.ids().first().and_then(Id::as_i64).unwrap_or_default(),
    };
    Ok(v!([
        v!(["state", "not in", v!(["cancel", "draft"])]),
        v!(["move_type", "in", v!(["out_invoice", "out_receipt"])]),
        v!(["payment_state", "not in",
            v!(["in_payment", "paid", "reversed", "blocked", "invoicing_legacy"])]),
        v!(["invoice_date_due", "<", Value::Date(today)]),
        v!(["partner_id", "=", Value::from(partner_id)]),
    ]))
}

/// `_get_account_searchbar_sortings()`: the sort entries of the invoice list.
pub fn _get_account_searchbar_sortings() -> Object {
    vals! {
        "date": vals!{"label": "Date", "order": "invoice_date desc"},
        "duedate": vals!{"label": "Due Date", "order": "invoice_date_due desc"},
        "name": vals!{"label": "Reference", "order": "name desc"},
        "state": vals!{"label": "Status", "order": "payment_state"},
    }
}

/// `_get_account_searchbar_filters()`: the filter entries of the invoice list.
pub async fn _get_account_searchbar_filters(
    env: &odoo_orm::environments::Environment,
) -> OdooResult<Object> {
    Ok(vals! {
        "all": vals!{"label": "All", "domain": v!([])},
        "overdue_invoices": vals!{
            "label": "Overdue invoices",
            "domain": _get_overdue_invoices_domain(env, None).await?,
        },
        "invoices": vals!{
            "label": "Invoices",
            "domain": v!([v!(["move_type", "in", v!(["out_invoice", "out_refund", "out_receipt"])])]),
        },
        "bills": vals!{
            "label": "Bills",
            "domain": v!([v!(["move_type", "in", v!(["in_invoice", "in_refund", "in_receipt"])])]),
        },
    })
}

/// The `'invoices'` lambda of `_prepare_my_invoices_values` (portal.py:116):
/// the portal extra values of the invoices of one pager page (the ids of the
/// recordset when the user has no read access, contract §14).
async fn invoices_at_offset(
    req: &Request,
    domain: &Value,
    order: &str,
    pager_offset: i64,
    items_per_page: i64,
) -> OdooResult<Value> {
    let account_invoice = req.env()?.model("account.move");
    if account_invoice.has_access("read").await? {
        let invoices = account_invoice
            .search(domain, pager_offset, Some(items_per_page), Some(order))
            .await?;
        let mut items: Vec<Value> = Vec::new();
        for invoice in invoices.iter() {
            items.push(call_value(
                invoice.call("_get_invoice_portal_extra_values", &[], &Object::new()).await?,
            ));
        }
        Ok(Value::Array(items))
    } else {
        // AccountInvoice — the empty recordset
        Ok(ids_value(&account_invoice.browse(())))
    }
}

/// `portal_my_invoices(page=1, date_begin=None, date_end=None, sortby=None,
/// filterby=None, **kw)` — `/my/invoices` and `/my/invoices/page/<int:page>`
/// (`type='http'`, `auth="user"`, `website=True`).
async fn portal_my_invoices(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let page = params.opt_int("page")?.unwrap_or(1);
    let date_begin = params.opt_str("date_begin")?;
    let date_end = params.opt_str("date_end")?;
    let sortby = params.opt_str("sortby")?;
    let filterby = params.opt_str("filterby")?;
    let mut values =
        _prepare_my_invoices_values(req, page, date_begin, date_end, sortby, filterby, None, "/my/invoices")
            .await?;
    // the mut of `values.update({...})` below the `todo!`s of the portal calls
    let _ = &mut values;

    // pager
    // pager = portal_pager(**values['pager'])
    let pager: Value = {
        let pager_kwargs = values.get("pager").cloned().unwrap_or(Value::Bool(false));
        let _ = &pager_kwargs;
        todo!("TODO(port): portal.py:79 uses portal.controllers.portal.pager (addon portal)")
    };

    // content according to pager and archive selected
    // invoices = values['invoices'](pager['offset'])
    let invoices = {
        let offset = pager.get("offset").and_then(Value::as_i64).unwrap_or(0);
        let domain = values.get("invoices_domain").cloned().unwrap_or(Value::Array(Vec::new()));
        let order = values
            .get("invoices_order")
            .and_then(Value::as_str)
            .unwrap_or("invoice_date desc")
            .to_string();
        invoices_at_offset(req, &domain, &order, offset, _ITEMS_PER_PAGE).await?
    };

    // request.session['my_invoices_history'] = [i['invoice'].id for i in invoices][:100]
    let history: Vec<Value> = invoices
        .as_slice()
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.as_object().and_then(|item| item.get("invoice")).cloned())
        .take(100)
        .collect();
    {
        let mut session = req.session();
        session.set("my_invoices_history", Value::Array(history));
        req.set_session(session);
    }

    values.insert("invoices".into(), invoices);
    values.insert("pager".into(), pager);
    // return request.render("account.portal_my_invoices", values)
    render_template("account.portal_my_invoices", Some(values))
}

/// `_prepare_my_invoices_values(page, date_begin, date_end, sortby, filterby,
/// domain=None, url="/my/invoices")`: the rendering values of the invoice
/// list.
///
/// The `'invoices'` lambda of the Python dict is kept apart
/// ([`invoices_at_offset`]); the domain and the order it needs travel in the
/// `invoices_domain` / `invoices_order` values (the Python lambda captures
/// them).
#[allow(clippy::too_many_arguments)]
async fn _prepare_my_invoices_values(
    req: &Request,
    page: i64,
    date_begin: Option<&str>,
    date_end: Option<&str>,
    sortby: Option<&str>,
    filterby: Option<&str>,
    domain: Option<&Value>,
    url: &str,
) -> OdooResult<Object> {
    // values = self._prepare_portal_layout_values()
    let _ = (req, page, sortby, filterby, domain, url);
    let mut values: Object = {
        let _ = (date_begin, date_end);
        todo!("TODO(port): portal.py:92 uses portal.CustomerPortal._prepare_portal_layout_values (addon portal)")
    };
    let env = req.env()?;
    let account_invoice = env.model("account.move");

    // domain = Domain(domain or Domain.TRUE) & self._get_invoices_domain()
    let base = match domain {
        Some(domain) if domain.is_truthy() => Domain::new(domain)?,
        _ => Domain::true_(),
    };
    let mut domain = base.and_(_get_invoices_domain(None)?);

    let searchbar_sortings = _get_account_searchbar_sortings();
    // default sort by order
    let sortby = sortby.filter(|sortby| !sortby.is_empty()).unwrap_or("date");
    let order = searchbar_sortings
        .get(sortby)
        .and_then(|sort| sort.get("order"))
        .and_then(Value::as_str)
        .ok_or_else(|| super::missing_argument("_prepare_my_invoices_values", "sortby"))?
        .to_string();

    let searchbar_filters = _get_account_searchbar_filters(&env).await?;
    // default filter by value
    let filterby = filterby.filter(|filterby| !filterby.is_empty()).unwrap_or("all");
    // domain += searchbar_filters[filterby]['domain']
    let filter_domain = searchbar_filters
        .get(filterby)
        .and_then(|filter| filter.get("domain"))
        .cloned()
        .unwrap_or(Value::Bool(false));
    domain = domain.and_(Domain::new(&filter_domain)?);

    if date_begin.is_some_and(|date| !date.is_empty()) && date_end.is_some_and(|date| !date.is_empty()) {
        // domain += [('create_date', '>', date_begin), ('create_date', '<=', date_end)]
        domain = domain.and_(Domain::new(&v!([
            v!(["create_date", ">", Value::from(date_begin.unwrap())]),
            v!(["create_date", "<=", Value::from(date_end.unwrap())]),
        ]))?);
    }

    // the search_count of the pager, before the values move
    let domain_value = super::domain_value(&domain);
    let total = if account_invoice.has_access("read").await? {
        account_invoice.search_count(&domain_value, None).await?
    } else {
        0
    };
    let overdue_invoice_count = if account_invoice.has_access("read").await? {
        account_invoice
            .search_count(&_get_overdue_invoices_domain(&env, None).await?, None)
            .await?
    } else {
        0
    };

    // searchbar_filters = OrderedDict(sorted(searchbar_filters.items()))
    let mut keys: Vec<&String> = searchbar_filters.keys().collect();
    keys.sort();
    let sorted_filters: Object = keys
        .into_iter()
        .map(|key| (key.clone(), searchbar_filters[key.as_str()].clone()))
        .collect();

    values.insert("date".into(), Value::from(date_begin));
    // content according to pager and archive selected
    // lambda function to get the invoices recordset when the pager will be
    // defined in the main method of a route — see `invoices_at_offset`
    values.insert("invoices_domain".into(), domain_value);
    values.insert("invoices_order".into(), Value::from(&order));
    values.insert("page_name".into(), v!("invoice"));
    values.insert("pager".into(), v!({
        "url": url,
        "url_args": vals!{
            "date_begin": Value::from(date_begin),
            "date_end": Value::from(date_end),
            "sortby": sortby,
            "filterby": filterby,
        },
        "total": Value::Int(total),
        "page": Value::from(page),
        "step": Value::from(_ITEMS_PER_PAGE),
    }));
    values.insert("default_url".into(), Value::from(url));
    values.insert("searchbar_sortings".into(), Value::Object(searchbar_sortings));
    values.insert("sortby".into(), Value::from(sortby));
    values.insert("searchbar_filters".into(), Value::Object(sorted_filters));
    values.insert("filterby".into(), Value::from(filterby));
    values.insert("overdue_invoice_count".into(), Value::Int(overdue_invoice_count));
    Ok(values)
}

/// `portal_my_invoice_detail(invoice_id, access_token=None, report_type=None,
/// download=False, **kw)` — `/my/invoices/<int:invoice_id>` (`type='http'`,
/// `auth="public"`, `website=True`).
async fn portal_my_invoice_detail(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    // def portal_my_invoice_detail(self, invoice_id, access_token=None, report_type=None, download=False, **kw)
    let invoice_id = params.int("invoice_id")?;
    let access_token = params.opt_str("access_token")?;
    let report_type = params.opt_str("report_type")?;
    let download = params.get("download").map(Value::is_truthy).unwrap_or(false);

    // try:
    //     invoice_sudo = self._document_check_access('account.move', invoice_id, access_token)
    // except (AccessError, MissingError):
    //     return request.redirect('/my')
    let invoice_sudo: Records = match document_check_access(req, "account.move", invoice_id, access_token).await {
        Ok(invoice) => invoice,
        Err(exc) if exc.is_user_error() => return Ok(req.redirect("/my", 303, true).await?),
        Err(exc) => return Err(exc),
    };

    if report_type == Some("pdf") && download && invoice_sudo.get("state").await?.py_eq(&v!("posted")) {
        // Download the official attachment(s) or a Pro Forma invoice
        // docs_data = invoice_sudo._get_invoice_legal_documents_all(allow_fallback=True)
        let docs_data = ret_value(
            invoice_sudo
                .call("_get_invoice_legal_documents_all", &[], &vals! {"allow_fallback": true})
                .await?,
        )?;
        let docs_data = docs_data.as_slice().unwrap_or_default().to_vec();
        if docs_data.len() == 1 {
            let raw = docs_data[0]
                .as_object()
                .and_then(|doc| doc.get("content"))
                .cloned()
                .unwrap_or(Value::Bool(false));
            let raw = raw.as_binary().unwrap_or_default().to_vec();
            // headers = self._get_http_headers(invoice_sudo, report_type, raw, download)
            let headers: Vec<(&'static str, String)> = {
                let _ = (&invoice_sudo, report_type, &raw, download);
                todo!("TODO(port): portal.py:156 uses portal.CustomerPortal._get_http_headers (addon portal)")
            };
            // return request.make_response(raw, list(headers.items()))
            return make_response_with_headers(req, raw, &headers).await;
        } else {
            // filename = invoice_sudo._get_invoice_report_filename(extension='zip')
            let filename = ret_value(
                invoice_sudo
                    .call("_get_invoice_report_filename", &[], &vals! {"extension": "zip"})
                    .await?,
            )?
            .to_string();
            let zip_content = super::_build_zip_from_data(&Value::from_vec(docs_data.into_iter()))?;
            let headers = super::_get_headers(&filename, "zip", &zip_content)?;
            return make_response_with_headers(req, zip_content, &headers).await;
        }
    } else if matches!(report_type, Some("html") | Some("pdf") | Some("text")) {
        // has_generated_invoice = bool(invoice_sudo.invoice_pdf_report_id)
        let has_generated_invoice = !invoice_sudo.recs("invoice_pdf_report_id").await?.is_empty();
        req.update_context(vals! {"proforma_invoice": !has_generated_invoice})?;
        // If the partner's language is RTL, set the context language to match,
        // ensuring the report shows the correct text direction.
        let partner_lang = invoice_sudo.recs("partner_id").await?.get("lang").await?;
        let partner_lang = partner_lang.as_str().filter(|lang| !lang.is_empty());
        if let Some(partner_lang) = partner_lang {
            // request.env['res.lang']._get_data(code=partner_lang).direction == 'rtl'
            let lang_data = ret_value(
                req.env()?
                    .model("res.lang")
                    .call("_get_data", &[], &vals! {"code": partner_lang})
                    .await?,
            )?;
            if lang_data.get("direction").and_then(Value::as_str) == Some("rtl") {
                req.update_context(vals! {"lang": partner_lang})?;
            }
        }
        // Use the same default template as the sending flow (partner >
        // journal > default). This is not perfect as the invoice can still
        // have been computed with another template, but it's a slight
        // fix/imp for stable.
        // pdf_report_name = invoice_sudo.env['account.move.send']
        //     ._get_default_pdf_report_id(invoice_sudo).report_name
        let account_move_send = req.env()?.model("account.move.send");
        let pdf_report = call_recs(
            account_move_send
                .call("_get_default_pdf_report_id", &[ids_value(&invoice_sudo)], &Object::new())
                .await?,
            &account_move_send,
        );
        let pdf_report_name = pdf_report.get("report_name").await?.to_string();
        // return self._show_report(model=invoice_sudo, report_type=report_type,
        //     report_ref=pdf_report_name, download=download)
        let _ = (report_type, download, &pdf_report_name);
        todo!("TODO(port): portal.py:174 uses portal.CustomerPortal._show_report (addon portal)")
    }

    let values = _invoice_get_page_view_values(&invoice_sudo, access_token, &args.kwargs).await?;
    // return request.render("account.portal_invoice_page", values)
    render_template("account.portal_invoice_page", Some(values))
}

/// `self._document_check_access('account.move', invoice_id, access_token)` of
/// `portal_my_invoice_detail`: the document of the route, sudoed, after the
/// access-token check.
///
/// INTEGRATION: the method belongs to `portal.CustomerPortal` (addon portal,
/// not ported yet); the caller keeps the `except (AccessError, MissingError)`
/// redirect. The `AccessError` / `MissingError` of the port are the user
/// errors of [`OdooError::is_user_error`].
async fn document_check_access(
    req: &Request,
    model_name: &str,
    document_id: i64,
    access_token: Option<&str>,
) -> OdooResult<Records> {
    let _ = (req, model_name, document_id, access_token);
    todo!("TODO(port): portal.py:147 uses portal.CustomerPortal._document_check_access (addon portal)")
}

/// `portal_my_journal_unsubscribe(journal_id, **kw)` —
/// `/my/journal/<int:journal_id>/unsubscribe` (`type='http'`,
/// `auth="public"`, `methods=['GET', 'POST']`, `website=True`): the
/// unsubscribe page of the journal invoice-notification e-mail.
async fn portal_my_journal_unsubscribe(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let journal_id = params.int("journal_id")?;
    let kw = &args.kwargs;

    // def _render(ctx, status=200):
    //     return request.render('account.portal_my_journal_mail_notifications', ctx, status=status)
    macro_rules! _render {
        ($ctx:expr) => {
            _render!($ctx, 200)
        };
        ($ctx:expr, $status:expr) => {{
            let mut response = render_template("account.portal_my_journal_mail_notifications", Some($ctx))?;
            response.set_status($status);
            Ok::<Response, OdooError>(response)
        }};
    }

    // if access_token := kw.get('token'):
    let access_token = kw.get("token").and_then(Value::as_str).filter(|token| !token.is_empty());
    let env = req.env()?;
    let token_data: Value = if let Some(access_token) = access_token {
        // try:
        //     token_data = verify_hash_signed(request.env(su=True),
        //         request.env['account.journal']._get_journal_notification_unsubscribe_scope(),
        //         access_token)
        // except ValueError:
        //     return _render({'error': _('Invalid token')}, 403)
        let scope = ret_value(
            env.model("account.journal")
                .call("_get_journal_notification_unsubscribe_scope", &[], &Object::new())
                .await?,
        )?
        .to_string();
        // the secret of `tools.verify_hash_signed` (misc.py:1863): it falls
        // back on `database.secret`, read with superuser rights
        let su_env = env.derived(None, None, Some(true))?;
        let secret = ret_value(
            su_env
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_param", &[v!("database.secret")], &Object::new())
                .await?,
        )?
        .to_string();
        let token_data = match verify_hash_signed(&scope, access_token, secret.as_bytes()) {
            Ok(token_data) => token_data,
            // the ValueError of the Python version (unknown version, bad token)
            Err(_) => return _render!(vals! {"error": "Invalid token"}, 403),
        };
        // if not token_data or token_data.get('journal_id') != journal_id:
        let matches = token_data
            .as_ref()
            .and_then(|data| data.get("journal_id"))
            .map(|journal| journal.py_eq(&Value::from(journal_id)))
            .unwrap_or(false);
        if !token_data.as_ref().is_some_and(Value::is_truthy) || !matches {
            return _render!(vals! {"error": "Invalid token"}, 403);
        }
        token_data.unwrap_or(Value::Bool(false))
    } else {
        Value::Bool(false)
    };
    let journal = if access_token.is_some() {
        // journal = request.env['account.journal'].sudo().browse(journal_id)
        env.model("account.journal").sudo(true).browse(vec![Id::Db(journal_id)])
    } else {
        // Legacy link for authenticated user trying to unsubscribe (needs
        // access rights on journal)
        env.model("account.journal").browse(vec![Id::Db(journal_id)])
    };

    // if access_token:
    //     email_to_unsubscribe = email_normalize(token_data.get('email_to_unsubscribe'), strict=False)
    // else:
    //     emails = email_normalize_all(journal.incoming_einvoice_notification_email or '')
    //     if len(emails) != 1:
    //         return _render({'error': _('Deprecated link')}, 410)
    //     email_to_unsubscribe = emails[0]
    let email_to_unsubscribe: Option<String> = if access_token.is_some() {
        email_normalize(
            token_data.get("email_to_unsubscribe").and_then(Value::as_str).unwrap_or_default(),
            false,
        )
    } else {
        let notification_email = journal.get("incoming_einvoice_notification_email").await?;
        let emails = email_normalize_all(notification_email.as_str().unwrap_or_default());
        if emails.len() != 1 {
            return _render!(vals! {"error": "Deprecated link"}, 410);
        }
        emails.into_iter().next()
    };

    // if not journal.exists() or not email_to_unsubscribe:
    //     return _render({'error': _('Already unsubscribed')}, 404)
    if journal.exists().await?.is_empty() || email_to_unsubscribe.is_none() {
        return _render!(vals! {"error": "Already unsubscribed"}, 404);
    }
    let email_to_unsubscribe = email_to_unsubscribe.unwrap_or_default();

    // if not journal.has_access('write'):
    //     return _render({'error': _('Invalid token')}, 403)
    if !journal.has_access("write").await? {
        return _render!(vals! {"error": "Invalid token"}, 403);
    }

    // journal = journal.with_company(journal.sudo().company_id.id)
    let company_id = journal.sudo(true).get("company_id").await?.to_i64().unwrap_or_default();
    let company = env.model("res.company").browse(vec![Id::Db(company_id)]);
    let journal = journal.with_company(&company).await?;

    let notification_email = journal.get("incoming_einvoice_notification_email").await?;
    let all_recipients = email_normalize_all(notification_email.as_str().unwrap_or_default());
    let email_found = all_recipients.iter().any(|r| *r == email_to_unsubscribe);

    // if not email_found:
    //     return _render({'error': _('Already unsubscribed')}, 404)
    if !email_found {
        return _render!(vals! {"error": "Already unsubscribed"}, 404);
    }

    // if request.httprequest.method == 'POST':
    //     journal._unsubscribe_invoice_notification_email(email_to_unsubscribe)
    //     return _render({'journal': journal, 'email': email_to_unsubscribe, 'completed': True})
    if req.method().as_str() == "POST" {
        journal
            .call(
                "_unsubscribe_invoice_notification_email",
                &[Value::from(&email_to_unsubscribe)],
                &Object::new(),
            )
            .await?;
        return _render!(vals! {
            // a recordset cannot travel in the rendering values (contract §14):
            // the ids travel, like in the RPC shape
            "journal": ids_value(&journal),
            "email": email_to_unsubscribe,
            "completed": true,
        });
    }

    _render!(vals! {
        "journal": ids_value(&journal),
        "email": email_to_unsubscribe,
    })
}

// ------------------------------------------------------------
// My Home
// ------------------------------------------------------------

/// `_prepare_my_account_rendering_values(*args, **kwargs)`: the rendering
/// values of the `/my/account` page, extended with the invoice sending
/// methods and the EDI formats of the partner.
pub async fn _prepare_my_account_rendering_values(
    req: &Request,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Object> {
    // rendering_values = super()._prepare_my_account_rendering_values(*args, **kwargs)
    let mut rendering_values: Object = {
        let _ = (req, args, kwargs);
        todo!("TODO(port): portal.py:228 uses portal.CustomerPortal._prepare_my_account_rendering_values (addon portal)")
    };
    rendering_values.insert("invoice_sending_methods".into(), v!({"email": "by Email"}));
    // 'invoice_edi_formats': dict(request.env['res.partner']
    //     ._fields['invoice_edi_format']._description_selection(request.env))
    let res_partner = req.env()?.model("res.partner");
    let field = res_partner.class().get_field("invoice_edi_format")?;
    let selection =
        odoo_orm::fields_selection::selection_description_selection(field, &res_partner).await?;
    let mut edi_formats = Object::new();
    for (key, label) in selection {
        edi_formats.insert(key, Value::from(label));
    }
    rendering_values.insert("invoice_edi_formats".into(), Value::Object(edi_formats));
    Ok(rendering_values)
}

// ------------------------------------------------------------
// Address form - additional identifiers
// ------------------------------------------------------------

/// Whether a whitelist value contains ``key`` (a list / set / dict of keys).
fn whitelist_contains(whitelist: &Value, key: &str) -> bool {
    match whitelist {
        Value::Object(object) => object.contains_key(key),
        items @ (Value::Array(_) | Value::Tuple(_)) => items
            .as_slice()
            .unwrap_or_default()
            .iter()
            .any(|item| item.as_str() == Some(key)),
        _ => false,
    }
}

/// `_get_checkout_additional_identifiers_metadata(country)`: return additional
/// identifiers for a country.
pub async fn _get_checkout_additional_identifiers_metadata(
    req: &Request,
    country: &Value,
) -> OdooResult<Object> {
    // if not country: return {}
    if !country.is_truthy() {
        return Ok(Object::new());
    }
    let env = req.env()?;
    let res_partner = env.model("res.partner");
    // whitelist = ResPartner._get_portal_additional_identifiers_whitelist(
    //     company=request.env.company, country=country)
    let whitelist = call_value(
        res_partner
            .call(
                "_get_portal_additional_identifiers_whitelist",
                &[],
                &vals! {
                    "company": ids_value(&env.company().await?),
                    "country": country.clone(),
                },
            )
            .await?,
    );
    // metadata = {
    //     key: ResPartner._lazy_translate_additional_identifiers_metadata(entry)
    //     for key, entry in ResPartner._get_all_additional_identifiers_metadata().items()
    //     if key in whitelist
    // }
    let all = call_value(
        res_partner
            .call("_get_all_additional_identifiers_metadata", &[], &Object::new())
            .await?,
    );
    let mut metadata: Vec<(String, Object)> = Vec::new();
    for (key, entry) in all.as_object().map(|o| o.iter()).unwrap_or_default() {
        if whitelist_contains(&whitelist, key) {
            let translated = call_value(
                res_partner
                    .call("_lazy_translate_additional_identifiers_metadata", &[entry.clone()], &Object::new())
                    .await?,
            );
            metadata.push((key.clone(), translated.as_object().cloned().unwrap_or_default()));
        }
    }
    // for key, entry in sorted(metadata.items(), key=lambda item: item[1].get('sequence', 100))
    metadata.sort_by_key(|(_, entry)| entry.get("sequence").and_then(Value::as_i64).unwrap_or(100));
    let mut result = Object::new();
    for (key, entry) in metadata {
        // {'label': entry.get('label') or key, 'placeholder': ..., 'help': ...}
        result.insert(
            key.clone(),
            v!({
                "label": match entry.get("label") {
                    Some(label) if label.is_truthy() => label.to_string(),
                    _ => key.clone(),
                },
                "placeholder": match entry.get("placeholder") {
                    Some(placeholder) if placeholder.is_truthy() => placeholder.to_string(),
                    _ => String::new(),
                },
                "help": match entry.get("help") {
                    Some(help) if help.is_truthy() => help.to_string(),
                    _ => String::new(),
                },
            }),
        );
    }
    Ok(result)
}

/// `_prepare_address_form_values(partner_sudo, *args, **kwargs)`: the
/// rendering values of the address form, extended with the additional
/// identifiers metadata of the billing address.
pub async fn _prepare_address_form_values(
    req: &Request,
    partner_sudo: Option<&Records>,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Object> {
    // rendering_values = super()._prepare_address_form_values(partner_sudo, *args, **kwargs)
    let mut rendering_values: Object = {
        let _ = (req, partner_sudo, args, kwargs);
        todo!("TODO(port): portal.py:263 uses portal.CustomerPortal._prepare_address_form_values (addon portal)")
    };
    // if rendering_values['is_used_as_billing']:
    if rendering_values.get("is_used_as_billing").map(Value::is_truthy).unwrap_or(false) {
        let metadata = _get_checkout_additional_identifiers_metadata(
            req,
            rendering_values.get("country").unwrap_or(&Value::Bool(false)),
        )
        .await?;
        // current_partner = partner_sudo or rendering_values['current_partner']
        let current_partner = match partner_sudo {
            Some(partner) if !partner.is_empty() => ids_value(partner),
            _ => rendering_values.get("current_partner").cloned().unwrap_or(Value::Bool(false)),
        };
        // 'partner_additional_identifiers': current_partner.additional_identifiers or {}
        let identifiers = match current_partner {
            Value::Int(_) | Value::Array(_) | Value::Tuple(_) => {
                let partner = recs_of_value(
                    &current_partner,
                    &req.env()?.model("res.partner"),
                );
                let identifiers = partner.get("additional_identifiers").await?;
                if identifiers.is_truthy() {
                    identifiers
                } else {
                    Value::Object(Object::new())
                }
            }
            _ => Value::Object(Object::new()),
        };
        rendering_values.insert("additional_identifiers_metadata".into(), Value::Object(metadata));
        rendering_values.insert("partner_additional_identifiers".into(), identifiers);
    }
    Ok(rendering_values)
}

/// `@http.route() portal_address_country_info(country, address_type, **kw)`:
/// the bare `@route()` re-registers the route of the parent
/// (`/my/address/country_info/<model("res.country"):country>`,
/// `type='jsonrpc'`, `auth='public'`, `methods=['POST']`, `website=True`,
/// `readonly=True`) with this handler, which adds the additional identifiers
/// metadata to the result.
async fn portal_address_country_info(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let country = params.get("country").cloned().unwrap_or(Value::Bool(false));
    let address_type = params
        .string("address_type")
        .map_err(|_| missing_argument("portal_address_country_info", "address_type"))?;
    // res = super().portal_address_country_info(country, address_type, **kw)
    let mut res: Object = {
        let _ = (req, country.clone(), address_type, &args.kwargs);
        todo!("TODO(port): portal.py:275 uses portal.CustomerPortal.portal_address_country_info (addon portal)")
    };
    // res['additional_identifiers_metadata'] = self._get_checkout_additional_identifiers_metadata(country)
    res.insert(
        "additional_identifiers_metadata".into(),
        Value::Object(_get_checkout_additional_identifiers_metadata(req, &country).await?),
    );
    jsonrpc_result(req, &Value::Object(res))
}

/// `_validate_address_values(address_values, *args, **kwargs)`: the address
/// form validation, extended with the individual-identifier check against the
/// VAT number. Returns `(invalid_fields, missing_fields, error_messages)`.
pub async fn _validate_address_values(
    req: &Request,
    address_values: &Object,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<(Object, Vec<Value>, Vec<String>)> {
    // invalid_fields, missing_fields, error_messages = super()._validate_address_values(
    //     address_values, *args, **kwargs)
    let (mut invalid_fields, missing_fields, mut error_messages): (Object, Vec<Value>, Vec<String>) = {
        let _ = (req, address_values, args, kwargs);
        todo!("TODO(port): portal.py:280 uses portal.CustomerPortal._validate_address_values (addon portal)")
    };
    let additional_identifiers = address_values
        .get("additional_identifiers")
        .cloned()
        .filter(|value| value.is_truthy())
        .unwrap_or_else(|| Value::Object(Object::new()));
    let res_partner = req.env()?.model("res.partner");
    // if address_values.get('vat'):
    if address_values.get("vat").map(Value::is_truthy).unwrap_or(false) {
        let mut individual_keys: Vec<Value> = Vec::new();
        for key in additional_identifiers.as_object().map(|o| o.keys()).unwrap_or_default() {
            // ResPartner._is_individual_identifier(key)
            let is_individual = ret_value(
                res_partner
                    .call("_is_individual_identifier", &[Value::from(key)], &Object::new())
                    .await?,
            )?
            .is_truthy();
            if is_individual {
                individual_keys.push(Value::from(key));
            }
        }
        if !individual_keys.is_empty() {
            // invalid_fields.update(individual_keys)
            for key in &individual_keys {
                let key = key.as_str().unwrap_or_default().to_string();
                invalid_fields.insert(key, Value::Bool(true));
            }
            // error_messages.append(request.env._(
            //     "An individual identifier cannot be combined with a VAT number."))
            error_messages.push(
                "An individual identifier cannot be combined with a VAT number.".to_string(),
            );
        }
    }
    Ok((invalid_fields, missing_fields, error_messages))
}

/// The routes of `portal.py`, in declaration order. `@http.route()` (the bare
/// decorator of `portal_address_country_info`) re-registers the route of the
/// parent controller with the same path — docs/HTTP_DESIGN.md §3 (a later
/// addon's `Route` with the same path extends the earlier one).
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();

    // @http.route(['/my/invoices', '/my/invoices/page/<int:page>'], type='http',
    //              auth="user", website=True)
    for path in ["/my/invoices", "/my/invoices/page/<int:page>"] {
        routes.push(Route {
            path,
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: vals! {"website": true},
            handler: http_handler!(portal_my_invoices),
        });
    }

    // @http.route(['/my/invoices/<int:invoice_id>'], type='http', auth="public", website=True)
    routes.push(Route {
        path: "/my/invoices/<int:invoice_id>",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::Public,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: vals! {"website": true},
        handler: http_handler!(portal_my_invoice_detail),
    });

    // @http.route(['/my/journal/<int:journal_id>/unsubscribe'], type='http',
    //              auth="public", methods=['GET', 'POST'], website=True)
    routes.push(Route {
        path: "/my/journal/<int:journal_id>/unsubscribe",
        methods: &["GET", "POST"],
        type_: RouteType::Http,
        auth: Auth::Public,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: vals! {"website": true},
        handler: http_handler!(portal_my_journal_unsubscribe),
    });

    // @http.route() — the override of portal's
    // `/my/address/country_info/<model("res.country"):country>` route
    routes.push(Route {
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
    });

    routes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `_get_invoices_domain`: the move types of each flavour. The legacy
    /// list form the searches take carries the explicit `&` of the
    /// conjunction.
    #[test]
    fn test_get_invoices_domain() {
        let leaves = |domain: Domain| -> Vec<String> {
            domain
                .iter_legacy()
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
        };
        // no m_type: all the invoice/refund/receipt types, in and out
        let all = leaves(_get_invoices_domain(None).unwrap());
        assert_eq!(all.len(), 3, "{all:?}");
        assert_eq!(all[0], "&", "{all:?}");
        assert!(all[1].contains("state"), "{all:?}");
        assert!(all[2].contains("out_invoice"), "{all:?}");
        assert!(all[2].contains("in_receipt"), "{all:?}");

        // m_type='out': only the out_* types
        let out = leaves(_get_invoices_domain(Some("out")).unwrap());
        assert!(out[2].contains("out_invoice"), "{out:?}");
        assert!(!out[2].contains("in_invoice"), "{out:?}");
        assert!(out[2].contains("out_receipt"), "{out:?}");

        // m_type='in': only the in_* types
        let in_domain = leaves(_get_invoices_domain(Some("in")).unwrap());
        assert!(in_domain[2].contains("in_invoice"), "{in_domain:?}");
        assert!(!in_domain[2].contains("out_invoice"), "{in_domain:?}");
        assert!(in_domain[2].contains("in_receipt"), "{in_domain:?}");
    }

    /// `_get_account_searchbar_sortings`: the label / order pairs, in order.
    #[test]
    fn test_get_account_searchbar_sortings() {
        let sortings = _get_account_searchbar_sortings();
        let keys: Vec<&str> = sortings.keys().map(String::as_str).collect();
        assert_eq!(keys, ["date", "duedate", "name", "state"]);
        let get = |key: &str| -> String {
            sortings
                .get(key)
                .and_then(|sort| sort.get("order"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        assert_eq!(get("date"), "invoice_date desc");
        assert_eq!(get("duedate"), "invoice_date_due desc");
        assert_eq!(get("name"), "name desc");
        assert_eq!(get("state"), "payment_state");
    }

    /// `_prepare_portal_counter_values`: the counters of the addon carry the
    /// `account.move` model, the read access, and the move_type domain of the
    /// flavour. The fallback counter is the parent's (a `todo!`, addon
    /// portal), so it is not exercised.
    #[tokio::test]
    async fn test_prepare_portal_counter_values() {
        use odoo_orm::environments::Environment;
        use odoo_orm::registry::Registry;

        let registry = Registry::init("portal_test_db", Vec::new());
        let env = Environment::detached(Arc::new(registry));

        let invoice = _prepare_portal_counter_values(&env, "invoice_count").await.unwrap();
        let invoice = invoice.as_slice().unwrap();
        assert_eq!(invoice[0], v!("account.move"));
        assert_eq!(invoice[2], v!("read"));
        let domain = invoice[1].as_slice().unwrap();
        assert!(
            domain.iter().any(|leaf| leaf.py_eq(&v!(["move_type", "in", v!(["out_invoice", "out_refund", "out_receipt"])]))),
            "{domain:?}"
        );

        let bill = _prepare_portal_counter_values(&env, "bill_count").await.unwrap();
        let bill = bill.as_slice().unwrap();
        assert_eq!(bill[0], v!("account.move"));
        let domain = bill[1].as_slice().unwrap();
        assert!(
            domain.iter().any(|leaf| leaf.py_eq(&v!(["move_type", "in", v!(["in_invoice", "in_refund", "in_receipt"])]))),
            "{domain:?}"
        );
    }

    /// `whitelist_contains`: the list and dict shapes of the whitelist.
    #[test]
    fn test_whitelist_contains() {
        assert!(whitelist_contains(&v!(["a", "b"]), "a"));
        assert!(!whitelist_contains(&v!(["a", "b"]), "c"));
        assert!(whitelist_contains(&v!({"a": 1, "b": 2}), "b"));
        assert!(!whitelist_contains(&v!({"a": 1}), "c"));
        assert!(!whitelist_contains(&Value::Bool(false), "a"));
    }
}
