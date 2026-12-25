# account-ctl-download_docs
- Crate: odoo_addon_account (`crates/addons/account`, files
  `src/controllers/download_docs.rs` + submodule directory
  `src/controllers/download_docs/`)
- Source: odoo/addons/account/controllers/ — download_docs.py (111), portal.py
  (292), terms.py (29), webmanifest.py (9)
- Status: complete (every symbol ported or `todo!()`ed; the gaps are the
  cross-addon calls into the `portal` controller — that addon is scaffolded,
  not ported — plus the lazy QWeb render seam listed below. `_build_zip_from_data`
  is implemented with the `zip` crate the lead added to the addon manifest)

## Ported
- `src/controllers/download_docs.rs` (the port of `download_docs.py`): the
  shared controller helpers of the unit (`http_handler!`, `merged_params`,
  `ret_value` / `ret_records` / `call_value` / `call_recs` / `ids_value` /
  `ids_of_value` / `recs_of_value` / `domain_value` — the dynamic-call shapes
  transcribed from the `account` model units' convention —, `missing_argument`,
  `make_response_with_headers`, `jsonrpc_result`, `render_template`); the
  module functions `_get_headers` (the four headers incl.
  `content_disposition(filename, 'attachment')`) and `rename_duplicates` (the
  nested function of `download_move_attachments`, with the ` (n)` suffix
  before the extension, the fresh `seen` slot of a renamed file and the
  no-extension base form); `get_zip_name` (the nested function: the
  VendorBills / CustomerInvoices / Documents subset checks over
  `moves.mapped('move_type')`, `request.env._(...)` as the English source
  strings); the `AccountDocumentDownloadController` routes + handlers
  (`download_invoice_attachments` — the `check_access('read')`, the
  `assert all(res_id and res_model == 'account.move')` as the internal error,
  the single-attachment branch (`raw` content, `_get_headers(name, mimetype)`),
  the multi branch (the `OrderedSet` of the `res_id`s, the single-invoice
  `_get_invoice_report_filename(extension='zip')` filename or
  `'invoices.zip'`, `_build_zip_from_attachments` with a strict bytes shape),
  `download_invoice_documents_filetype` — `line_ids.check_access('read')`, the
  `'all'` / filetype branches of `_get_invoice_legal_documents[_all]` with the
  truthiness guards and the comment about the export errors, the single /
  multi / empty response shapes where Python's `return None` becomes the
  empty-body response of `Response::load(None)`,
  `download_move_attachments` — the `move.name.replace('/', '_')` prefix, the
  `get_extension` rename, `_get_move_zip_export_docs`, the
  rename_duplicates + zip path); `_build_zip_from_data` — the in-memory
  `zipfile.ZipFile(buffer, 'w', ZIP_DEFLATED)` through `zip::ZipWriter` +
  `SimpleFileOptions::default().compression_method(Deflated)` over a
  `Cursor<Vec<u8>>`, one `start_file` + `write_all` per doc with the
  `bytes(doc_data['content'])` bytes-only strictness (a non-dict doc, a
  missing filename/content or a non-bytes content raise the internal error
  the Python TypeError/KeyError shapes stand for), `finish()` →
  `into_inner()` as `buffer.getvalue()`; `defs()` lists the 3 routes of
  `download_docs.py` in the Python order and appends `portal::defs()` and
  `terms::defs()`.
- `src/controllers/download_docs/portal.rs` (the port of `portal.py`, the
  `PortalAccount` extension of `portal.CustomerPortal`):
  `_prepare_portal_counter_values` (the three counters as
  `[model, domain, access]` values — overdue via
  `_get_overdue_invoices_domain`, invoice/bill via `_get_invoices_domain('out'/'in')`
  — and the `super()` fallback as `todo!`),
  `_invoice_get_page_view_values` (the `float(kwargs['amount'])` truthiness
  dance, the `_get_invoice_portal_extra_values` merge under `page_name`), 
  `_get_invoices_domain` (the `Domain(...) & Domain(...)` with the
  `_invoice/_refund/_receipt` suffix list per flavour),
  `_get_overdue_invoices_domain` (the five leaves incl.
  `fields.Date.context_today(request.env.user)` through
  `date_context_today` and the `partner_id or env.user.partner_id.id`
  fallback), `_get_account_searchbar_sortings` / `_get_account_searchbar_filters`
  (the label/order/domain tables, the overdue filter reusing the overdue
  domain), the `portal_my_invoices` route (the params, the values, the
  session `my_invoices_history` written back through `set_session` — the
  `[:100]` truncation and the `i['invoice'].id` read of the extra values —,
  the values update and the lazy render), `_prepare_my_invoices_values` (the
  `Domain(domain or TRUE) & _get_invoices_domain()`, the default
  sortby/filterby, the filter domain `+=`, the date_begin/date_end
  create_date leaves, the search_count/overdue_invoice_count with the
  `has_access('read')` guards, the `OrderedDict(sorted(...))` filter table,
  the full pager value dict with `_items_per_page`), the invoices lambda as
  `invoices_at_offset` (the search with order/limit/offset and the
  `_get_invoice_portal_extra_values` list, or the empty recordset ids when no
  read access), `portal_my_invoice_detail` (the
  `_document_check_access` / `except (AccessError, MissingError)` →
  `request.redirect('/my')` shape kept as a match on the user errors, the
  `report_type == 'pdf' and download and state == 'posted'` download branch
  (the single legal document response and the zip branch with
  `_get_invoice_report_filename`), the html/pdf/text branch (the
  `proforma_invoice` context, the RTL partner-language switch through
  `res.lang._get_data(code=..).direction`, the
  `account.move.send._get_default_pdf_report_id(..).report_name` chain, the
  `_show_report` todo) and the detail-page render),
  `portal_my_journal_unsubscribe` — fully ported (the `_render(ctx, status)`
  inner closure as a macro over the render seam + `set_status`; the
  `verify_hash_signed` flow — the su env, the
  `account.journal._get_journal_notification_unsubscribe_scope`, the
  `database.secret` fallback read like `tools.misc.verify_hash_signed`, the
  ValueError→403 'Invalid token' mapping, the `token_data['journal_id']`
  check; the sudo/browse split of the token vs legacy link; the
  `email_normalize(..., strict=False)` / `email_normalize_all` flows, the
  'Deprecated link' 410, the `exists()`/`has_access('write')` guards, the
  `with_company` chain, the recipient re-check and the POST branch calling
  `_unsubscribe_invoice_notification_email`),
  `_prepare_my_account_rendering_values` (the super todo + the
  `invoice_sending_methods` dict and `invoice_edi_formats` through
  `odoo_orm::fields_selection::selection_description_selection` — the port of
  `ResPartner._fields['invoice_edi_format']._description_selection(env)`),
  `_get_checkout_additional_identifiers_metadata` (the whitelist /
  `_lazy_translate_additional_identifiers_metadata` / all-metadata dynamic
  calls, the `sequence` default-100 stable sort, the label/placeholder/help
  `or` fallbacks), `_prepare_address_form_values` (the super todo + the
  `is_used_as_billing` branch with the
  `partner_additional_identifiers or {}`), the bare `@http.route()`
  `portal_address_country_info` re-registered on portal's path with the
  `additional_identifiers_metadata` addition, `_validate_address_values` (the
  super todo + the individual-identifier-vs-VAT check appending the
  `request.env._` message); `defs()` — the two `/my/invoices` paths, the
  detail route, the unsubscribe route (`methods=['GET', 'POST']`), the
  country_info override (JsonRpc, public, POST, readonly), all
  `website=True` through `routing`.
- `src/controllers/download_docs/terms.rs` (the port of `terms.py`):
  `sitemap_terms` (the `qs.lower() not in '/terms'` substring guard, the
  `ir.config_parameter.sudo().get_bool('account.use_invoice_terms')` and the
  `env.company.terms_type == 'html'` gate, the `{'loc': '/terms'}` yield as a
  one-entry list), `terms_conditions` (the same gate + the
  `http_routing.http_error` page with the Oops / invalid-page messages, the
  `use_invoice_terms` / `company` values), `defs()` — `/terms` with
  `website=True` and the `sitemap` decorator kwarg carried as the
  `"sitemap_terms"` marker in `routing`.
- `src/controllers/download_docs/webmanifest.rs` (the port of
  `webmanifest.py`): the `_has_share_target()` override returning `true`,
  with the INTEGRATION note on wiring `web`'s `_get_webmanifest` to it.
- Tests (13): `_get_headers` (the four header pairs and the RFC 6266 filename
  form), `rename_duplicates` (the ` (n)` forms, no-extension names, the fresh
  slot of a renamed file), `get_extension`, `merged_params`, the whole route
  table of `defs()` (9 routes: paths, types, auths, readonly, methods,
  website, sitemap markers), `_get_invoices_domain` (the `&` legacy form and
  the per-flavour move types), `_get_account_searchbar_sortings`,
  `_prepare_portal_counter_values` (invoice/bill counters against a detached
  registry fixture), `whitelist_contains`, `sitemap_terms` (the entry, the qs
  guard, the plain-terms negative) with an `ir.config_parameter` /
  `res.users` / `res.company` fixture, the `/terms` route shape,
  `_has_share_target`, and `test_build_zip_from_data` (two documents → the
  zip reads back with the same entry names and contents, both entries
  `CompressionMethod::Deflated`).

## Not ported (todo!() in code)
- `render_template` (the `request.render` of `portal.py` / `terms.py`) — the
  `Handler` futures cannot call `Request::render` because its future is not
  `Send` (unit http-core; the `!lazy` branch holds `&Response` across an
  await while `ResponseBody` carries an axum body that is `!Sync`). The
  helper is the verbatim `lazy=true` branch of `Request::render`
  (`set_default` on a fresh response), so the route logic stays ported; the
  rendering itself is `Response::render`'s own `todo!` until the ir.qweb
  engine exists.
- `_prepare_portal_counter_values` fallback (portal.py:26) — uses
  `portal.CustomerPortal._prepare_portal_counter_values` (addon portal).
- `_invoice_get_page_view_values` (portal.py:40) — uses
  `portal.CustomerPortal._get_page_view_values` (addon portal).
- `portal_my_invoices` (portal.py:79) — uses
  `portal.controllers.portal.pager` (addon portal).
- `_prepare_my_invoices_values` (portal.py:92) — uses
  `portal.CustomerPortal._prepare_portal_layout_values` (addon portal).
- `portal_my_invoice_detail` (portal.py:147) — uses
  `portal.CustomerPortal._document_check_access` (addon portal); the
  `except (AccessError, MissingError)` → `/my` redirect is kept around it.
- `portal_my_invoice_detail` (portal.py:156) — uses
  `portal.CustomerPortal._get_http_headers` (addon portal) in the single-PDF
  download branch.
- `portal_my_invoice_detail` (portal.py:174) — uses
  `portal.CustomerPortal._show_report` (addon portal).
- `_prepare_my_account_rendering_values` (portal.py:228) — the
  `super()._prepare_my_account_rendering_values(...)` (addon portal).
- `_prepare_address_form_values` (portal.py:263) — the
  `super()._prepare_address_form_values(...)` (addon portal).
- `portal_address_country_info` (portal.py:275) — the
  `super().portal_address_country_info(...)` (addon portal).
- `_validate_address_values` (portal.py:280) — the
  `super()._validate_address_values(...)` (addon portal).

## Dropped (no Rust equivalent needed)
- Nothing wholesale. The `'invoices'` lambda of the Python values dict cannot
  be a `Value` — it became [`invoices_at_offset`] plus the
  `invoices_domain` / `invoices_order` values (see Deviations).

## Deviations from the Python behaviour
- The `Controller` classes become routes + handlers (docs/HTTP_DESIGN.md
  §3). The bare `@http.route()` of `portal_address_country_info` is one
  explicit `Route` on the parent's path — the routing map merges it over the
  portal route (same path, same method).
- `request.render(t, ctx, status=..)` (the journal-unsubscribe `_render`)
  goes through `render_template` + `set_status`; the other renders are the
  lazy seam (see Not ported).
- Recordsets in rendering values travel as their ids (`'company'`,
  `'journal'`, `'current_partner'`, and the `'invoices'` list items whose
  `'invoice'` key is the ids value of unit account-mdl-account_move_7's
  `_get_invoice_portal_extra_values` port) — contract §14.
- `verify_hash_signed`: every `Err` of the odoo-tools port (unknown token
  version, bad base64 — the Python `ValueError`s) lands on the 403
  'Invalid token' page; the Python `except ValueError` is narrower but the
  port's error taxonomy has one internal kind. `Ok(None)` (bad signature or
  expired) is the Python `None` return → same 403 page.
- `download_invoice_documents_filetype`: Python's `elif` also calls
  `_get_invoice_legal_documents(filetype, ...)` with `filetype='all'` when
  the `_all` result is empty (it always returns `[]` for `'all'`); the port
  skips that second call — no observable difference.
- The `'invoices'` lambda of `_prepare_my_invoices_values` is the
  [`invoices_at_offset`] function; its captured domain/order travel in the
  returned dict as the extra `invoices_domain` / `invoices_order` keys (the
  template never reads them; the route removes the need by resolving the
  list before updating `values`).
- `journal.with_company(journal.sudo().company_id.id)` browses the id on
  `res.company` (the port's `with_company` takes a recordset); a falsy
  `company_id` becomes company 0 instead of an empty recordset —
  `with_company(False)` has no port equivalent on the recordset API.
- The kwarg flags (`download`, `allow_fallback`) and `access_token := kw.get('token')`
  are read by Python truthiness (`Value::is_truthy`), so the string forms
  the query string carries behave like in Python.
- `name.replace('/', '_')` on `move.name`, the `set()` of the move types
  (sort + dedup) and the `OrderedSet` of the invoice ids
  (`odoo_tools::misc::collections::OrderedSet`) reproduce the Python shapes.
- `'date': date_begin` keeps `null` for the Python `None` (not `''`).

## Dependencies added
- None by this unit. The lead added `zip = "2.6"` to
  `crates/addons/account/Cargo.toml` (not a `[workspace.dependencies]`
  entry; the 2.6.1 the lock file already carries for odoo-tools' `zip_dir`),
  and the unit crate was regenerated with it — `_build_zip_from_data` uses
  it.

## For the integrator
- `_build_zip_from_data` is implemented with the `zip` crate
  (`zip::ZipWriter` + `SimpleFileOptions::compression_method(Deflated)` over
  `Cursor<Vec<u8>>`); nothing left to do there.
- The `portal` addon controllers (odoo/addons/portal/controllers/portal.py,
  `CustomerPortal` + `pager`) are scaffolded but not ported. Once their unit
  lands, replace the 9 portal `todo!`s of portal.rs (line numbers in the
  list above): `_prepare_portal_counter_values` fallback,
  `_get_page_view_values`, `pager`, `_prepare_portal_layout_values`,
  `_document_check_access` (keeping the user-error match → `/my` redirect),
  `_get_http_headers`, `_show_report`, and the three `super()` calls
  (`_prepare_my_account_rendering_values`, `_prepare_address_form_values`,
  `_validate_address_values`) plus the parent's
  `portal_address_country_info` result. The account crate already depends on
  `odoo_addon_portal`, so the calls are `odoo_addon_portal::controllers::
  portal::...` once that unit exposes them.
- `render_template` (download_docs.rs): replace its body with
  `req.render(template, qcontext, true).await` when http-core's render
  future is `Send` — and the QWeb rendering itself stays `Response::render`'s
  todo until ir.qweb exists.
- `web`'s `_get_webmanifest` (unit web-ctl-session) must resolve the most
  derived `_has_share_target` of the installed addons — the account override
  lives in `download_docs::webmanifest::_has_share_target` — the way the
  routing map merges `Route`s; the Python override chain has no automatic
  equivalent for non-route controller methods.
- The `/terms` route carries `"sitemap": "sitemap_terms"` in `routing` — the
  sitemap generation (website / ir.http) must call
  `download_docs::terms::sitemap_terms(env, rule, qs)`.
- Dynamic model calls that resolve once the ORM/base/account model units
  land: `ir.attachment` (`check_access`, the `raw`/`name`/`mimetype`/
  `res_id`/`res_model` fields, `_build_zip_from_attachments` — unit
  account's `ir_attachment.py`), `account.move` (`check_access`, `has_access`,
  `search`, `search_count`, `line_ids`, `state`, `name`, `_get_invoice_report_filename`,
  `_get_invoice_legal_documents`, `_get_invoice_legal_documents_all`,
  `_get_move_zip_export_docs`, `_get_invoice_portal_extra_values`),
  `account.move.send` (`_get_default_pdf_report_id`),
  `account.journal` (`_get_journal_notification_unsubscribe_scope`,
  `_unsubscribe_invoice_notification_email`, `incoming_einvoice_notification_email`,
  `has_access`, `sudo`), `ir.config_parameter` (`get_bool`, `get_param`),
  `res.lang` (`_get_data`), `res.partner`
  (`_get_portal_additional_identifiers_whitelist`,
  `_get_all_additional_identifiers_metadata`,
  `_lazy_translate_additional_identifiers_metadata`,
  `_is_individual_identifier`, the `invoice_edi_format` /
  `additional_identifiers` fields), `res.company` (`with_company` comodel).
- The route paths keep the Python converter syntax verbatim
  (`<models("ir.attachment"):attachments>`, `<model("res.country"):country>`);
  the `models`/`model` converters of the routing map browse through the
  request env (their `to_python` is the routing-map unit's `todo!`).
- `Domain` values travel as the legacy list (`domain_value` /
  `iter_legacy()` — the legacy form carries the explicit `&` prefix of the
  conjunction, as the `test_get_invoices_domain` fixture shows).
- The unit scratch crate `porting/tmp/units/account-ctl-download_docs` was
  generated at 20:42 with the addon manifest's dependency list (odoo,
  odoo-tools, odoo-orm, odoo-http, serde_json, chrono, regex,
  unicode-normalization, sha2); everything used here comes from that list.
## Integration pass (account-integration, 2026-12-23)
- Nothing rewired here: the portal helper calls stay `todo!()` (the portal addon is
  still a scaffold crate; the account crate already depends on it), and the
  QWeb render stays `Response::render`'s todo. The route table is aggregated by
  `controllers::defs()` unchanged.
