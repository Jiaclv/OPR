# portal-ctl-mail
- Crate: odoo_addon_portal (`crates/addons/portal/src/controllers/mail.rs` + the
  `mail/` submodule directory, one submodule per Python file)
- Source: addons/portal/controllers/portal.py, thread.py, mail.py,
  message_reaction.py, web.py
- Status: partial — all 5 Python files are ported with every symbol; the
  `todo!()` seams are the other units the controllers call (portal.utils, the
  mail controllers, the mail Store machinery, the web utils). `check` is clean
  (0 errors / 0 warnings), `test` passes 15/15.

## Ported
- mail.rs (entry): the `http_handler!` macro (docs/HTTP_DESIGN.md §3 closure
  form), the submodule declarations and `defs()` in the import order of the
  Python `controllers/__init__.py` (mail.py → portal.py → web.py;
  message_reaction.py / thread.py add no `@route`), plus the shared helpers:
  `ret_value` / `ret_object` / `ret_records` (the `Ret` crossing conventions),
  `has_field` / `has_method` (the `hasattr` of the registry class),
  `field_description_string` (`field._description_string`), `required_kw`
  (the `TypeError` of a missing parameter), `int_or_none` (the
  `partner_id and int(partner_id)` binding), `value_isdigit`
  (`str.isdigit`), and `render_template` (the eager `request.render` — the
  lazy `Response::render` future is not `Send`, so a `Handler` future cannot
  call it; renders through `ir.ui.view._render_template`, same as
  web-ctl-session).
- mail/urls.rs: the `werkzeug.urls` primitives the Python files lean on —
  `url_quote` (safe='/', UTF-8 `%XX`), `url_encode_pairs` (`url_encode`,
  `sort=True` of mail.py), `ParsedUrl::parse` / `decode_query`
  (`parse_qsl(keep_blank_values=True)`, `+` as space) / `replace_query` /
  `to_url` (`url_parse` + `URL.replace(query=..).to_url()`), and the
  percent decode/encode (`urlencoding` is not a dependency of this unit, so
  the same encoding as `odoo_http::requestlib::url_encode` is spelled out).
  5 tests.
- mail/portal.rs (portal.py, 1188 lines): `pager` (the SEO page list with the
  ellipses windows, `url_args`), `get_records_pager` (the access-url + fresh
  `_portal_ensure_token` link, the ids convention for the record side),
  `_build_url_w_params` (dedup keeps the first value per key, like
  `MultiDict.to_dict()`), `get_error`, and the full `CustomerPortal`:
  `_prepare_portal_layout_values` (the `portal.entry` `_read_group
  groupby=["category"] aggregates=["id:recordset"]` dict, the non-alert cards
  concat + sorted, the hidden cards search, the sales-user ladder over
  `user_id` / `commercial_partner_id.user_id` with the `_is_public` guards),
  `_prepare_portal_counter_values` (the base `False, False, False`),
  `counters` (the sudo/has_access gate, the `limit=1` unless
  discuss_count/alert, the session `portal_counters` boolean cache),
  `home`, `account` (+ the X-Frame-Options / CSP headers),
  `_prepare_my_account_rendering_values`, `my_addresses`,
  `_prepare_address_data` (the child_of/`'|'` billing + delivery searches,
  the union with the own partner, the `_check_billing/delivery_address`
  filters), `portal_address`, `_prepare_address_form_values` (the full
  rendering dict: warnings, `cities_data` under `_enforce_city_choice`,
  `can_edit_country`, required fields, phone_code, countries/states/cities),
  `_get_default_country`, `portal_address_submit`,
  `save_edited_profile`, `_create_or_update_address` (validation gate, the
  `clean_context` + `no_vat_validation` context, create / write / same-
  address branches, `_onchange_phone_validation` through the hasattr guard,
  the `parent_name` ladder), `_parse_form_data` (the many2one/selection/
  authorized-fields conversion through `FieldDef::convert_to_cache`, the
  `additional_identifiers` dict, the zipcode alias, the city), 
  `_validate_address_values` (country/name/email change guards, the
  commercial-fields comparison in cache format, the additional-identifiers
  loop, the `single_email_re` check, the `_check_vat` on a `new_record`
  dummy with the ValidationError catch, identifier validation through
  `validation_error_message`, the required/mandatory-field sets),
  `_get_vat_validation_fields`, `_complete_address_values`, 
  `_are_same_addresses`, `_handle_extra_form_data`,
  `portal_address_country_info`, `portal_address_state_info`,
  `address_archive`, `security` (+ `_update_password` with the
  AccessDenied-message comparison and the session-token refresh),
  `deactivate_account` (`_check_credentials`, `_deactivate_portal_user`,
  `odoo_http::session::logout`, the `url_quote`d redirect),
  `attachment_remove`, `_document_check_access` (the sudo browse + exists +
  check_access with the consteq token fallback), `_get_page_view_values`,
  `_show_report` (the `_render_qweb_*` dynamic dispatch, the company gate),
  `_get_http_headers` (`content_disposition` of odoo-http) — and the 14
  `Route`s of the decorator table (incl. both `/my` and `/my/home`).
  8 tests (pager windows, get_error, the `_build_url_w_params` docstring
  examples, `str_isdigit`, the route table shape + routing extras, the
  required-argument errors, `int_or_none`, `value_isdigit`).
- mail/mail.rs (mail.py): `_redirect_to_generic_fallback` (the share-user
  `/my` redirect), `_redirect_to_record` (the `portal.mixin` ancestry check
  through `registry.descendants`, the public-user uid fallback, the sudo
  `check_access` + `consteq` token branch, `_get_access_action
  force_website=True`, the `ir.actions.act_url` pid/hash query append with
  `url_encode(sort=True)`), and the `/mail/unfollow` route re-declared with
  `website=True` over the mail controller's `auth='public', csrf=False`.
- mail/message_reaction.rs (message_reaction.py): `_get_reaction_author`
  (signature; body = the seams below).
- mail/thread.rs (thread.py): `_prepare_message_data` (signature),
  `_can_edit_message` (the message.model/res_id/_is_public gate), the two
  store handlers `store_mail_chatter_fetch` (`/mail/chatter_fetch`,
  audience everyone) and `store_portal_chatter_init`
  (`/portal/chatter_init`, readonly=False) with their registration
  documented and the store as the token `Value` (the mail-tls-store_handler
  convention), `_store_portal_thread_fields` (the Store.FieldList seam),
  `_get_portal_message_fetch_domain` (FULL — the model/res_id domain &
  `message_type in _get_customer_portal_message_types()` & 
  `~mail.message._get_empty_domain()` & `_get_share_message_domain()`),
  `_setup_portal_message_fetch_extra_domain` (Domain.TRUE). 2 tests (the
  legacy domain shape against a fixture registry, the TRUE default).
- mail/web.rs (web.py): `index`, `_login_redirect`, `web_client` (the seams
  below), a local `_web_client_readonly` predicate copy (web's returns
  False), and the 5 re-declared `Home` routes (`/`, `/web`, `/odoo`,
  `/odoo/<path:subpath>`, `/scoped_app/<path:subpath>`).

## Not ported (todo!() in code)
- `_redirect_to_generic_fallback` tail — `super()` of
  mail.controllers.mail.MailController (mail.py:17, unit mail-controllers).
- `_redirect_to_record` tails — the two `super()` returns (mail.py:36,
  mail.py:56, unit mail-controllers).
- `mail_action_unfollow` — the mail controller handler this route extends
  (mail.py:61, unit mail-controllers).
- `_get_reaction_author` — `super()` of the mail MessageReactionController +
  `odoo.addons.portal.utils.get_portal_partner` (message_reaction.py:10,
  units mail-controllers / portal-tls-utils).
- `_prepare_message_data` — `super()` + `get_portal_partner`
  (thread.py:16, units mail-controllers / portal-tls-utils).
- `_can_edit_message` — `get_portal_partner` (thread.py:28,
  unit portal-tls-utils) and the `super()` tail (thread.py:31,
  unit mail-controllers).
- `store_mail_chatter_fetch` — `ThreadController._get_thread_with_access`
  and `WebclientController._resolve_messages` (thread.py:46, unit
  mail-controllers) and every `store.*` step (thread.py:46-77, unit
  mail-tls-discuss); the whole body is one seam after the access_params
  parse.
- `store_portal_chatter_init` — `store.add_global_values` first
  (thread.py:88, unit mail-tls-discuss).
- `_store_portal_thread_fields` — `get_portal_partner` +
  `Store.FieldList.attr/one/from_method` (thread.py:106, units
  portal-tls-utils / mail-tls-discuss).
- `index` — `web.controllers.utils.is_user_internal` + the super `Home.index`
  (web.py:14, unit web-ctl-session).
- `_login_redirect` — `is_user_internal` + `_get_login_redirect_url`
  (web.py:19, unit web-ctl-session).
- `web_client` — `is_user_internal` + the super `Home.web_client`
  (web.py:25, unit web-ctl-session).

## Dropped (no Rust equivalent needed)
- `values['get_error'] = get_error` of `security` / `deactivate_account` —
  the template helper callable cannot cross the `Value` render context (the
  same pending ir.qweb callable-values seam as ir_http's
  `update_callable_values`); the key is not inserted and the local
  `get_error` function is exported for the integrator.

## Deviations from the Python behaviour
- werkzeug `Forbidden()` → `OdooError::access("403 Forbidden: ...")`: the
  HTTP status (403) is preserved through the AccessError variant; the
  exception *type* the JSON layer would report differs.
- `request.lang.code` (in `_complete_address_values`) →
  `req.best_lang()` falling back on `req.default_lang()` (no crash when no
  lang is bound).
- `ReportAction.with_company(model.company_id)` → the `allowed_company_ids`
  context (odoo-orm has no typed `with_company` wrapper).
- Recordsets inside the render values travel as ids (the docs/ORM_DESIGN.md
  §14 convention): `sales_user`, `portal_cards`, `portal_hidden_cards`,
  `partner_sudo` / `current_partner` / `commercial_partner` / `country` /
  `countries` / `state` / `states` / `city`, `object`, the
  billing/delivery address lists and the falsy-url `prev_record` /
  `next_record` of `get_records_pager`.
- `urls.url_encode` percent-encodes like `odoo_http::requestlib::url_encode`
  (space as `%20`, not werkzeug's `quote_plus` `+`). In
  `_build_url_w_params` with `remove_duplicates=False` the updated pairs are
  appended after the existing ones (`foo=bar&error=pay&foo=bar2&alice=bob`);
  the Python docstring's example order (`foo=bar&foo=bar2&error=pay`) does
  not correspond to any multidict-update semantics, so the test pins the
  implemented order (duplicates kept). `MultiDict.to_dict()` keeps the
  FIRST value of a duplicated key.
- `int(partner_id)` of a null/false param maps to the empty browse → the
  Forbidden branch (Python raises `TypeError` on `int(None)`); the
  `partner_id and int(partner_id)` call sites behave like Python.
- `str.isdigit` on form values uses ASCII digits (the pager's `page` uses
  the unicode `is_numeric`, like Python).
- `field._description_string(env)` → the local
  `field_description_string`: the `string` attribute, else the capitalized
  name with underscores → spaces (no translation).
- The Python sets (`_get_frontend_writable_fields`,
  `_commercial_fields`, required/mandatory fields) travel as arrays in
  first-occurrence order; the `invalid_fields | missing_fields` union of
  the submit feedback is sorted (Python set order is arbitrary).
- `_prepare_portal_counter_values` is a plain sync function returning
  `(False, False, False)`; the overrides of the other addons replace the
  function (no registration hook exists yet).
- The `/my/address/country_info/<model("res.country"):country>` handler
  reads the browsed record id from `args.path` — the ModelConverter itself
  is a `todo!()` in http-routing (ir_http.py:118).
- `verify_address_values` is consumed out of the form data but never read,
  exactly like the Python body (it is the override hook).

## Dependencies added
- none (the `regex` crate was already in the unit manifest; `urlencoding`
  is NOT — the percent-encoding is spelled out in mail/urls.rs).

## For the integrator
- Replace the `get_portal_partner` seams with
  `odoo_addon_portal::utils::get_portal_partner` (unit portal-tls-utils).
- Wire the four `super()` seams of mail.py and the store handlers into the
  mail controllers unit; register `store_mail_chatter_fetch` and
  `store_portal_chatter_init` with
  `odoo_addon_mail::tools::store_handler::store_handler_registry().add(..)`
  (`"/mail/chatter_fetch"`, audience everyone / `"/portal/chatter_init"`,
  audience everyone, readonly false) — their signatures take the `Store` as
  the token `Value`, per the mail-tls-store_handler convention; when the
  `Store` lands, port the documented Python steps (the portal_data context
  of thread.py:61 must carry `portal_thread_model`, per the
  portal-mdl-ir_http deviation).
- Wire `is_user_internal` / `_get_login_redirect_url` (web-ctl-session) and
  the `Home.index` / `Home.web_client` supers into mail/web.rs; the four
  web_client routes carry a local copy of web's `_web_client_readonly`
  predicate (web's returns False) because a hand-built `Route` needs the fn
  pointer — switch to the web unit's predicate if it is exported.
- Hand-built routes with extra routing args (`website`, `sitemap`,
  `list_as_website_content`) lose their typed fields (`type`, `auth`,
  `methods`, `csrf`, `readonly`) at merge time — `MergedRouting::from_route`
  (http-routing) projects them only when the routing mapping is empty; the
  routing-map unit should extend the projection (web-ctl-session's routes
  with extras share the issue).
- `security` / `deactivate_account` need the render-values callable
  convention for the `get_error` template helper (see Dropped); the local
  `portal::get_error` function is the callable to expose.
- `Records::search_count(domain, limit)` / `search_read` / `new_record` /
  `FieldDef::convert_to_cache` /
  `fields_selection::selection_get_values` / `registry.descendants` are
  used from the odoo-orm snapshot — nothing to do unless signatures moved.
