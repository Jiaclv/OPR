# portal-mdl-ir_http
- Crate: odoo_addon_portal (`crates/addons/portal/src/models/ir_http.rs` + the
  `ir_http/` submodule directory, one submodule per Python file)
- Source: addons/portal/models/ir_http.py, ir_qweb.py, ir_ui_view.py,
  mail_message.py, mail_thread.py, portal_entry.py, portal_mixin.py,
  res_config_settings.py, res_country.py, res_partner.py,
  res_users_apikeys_description.py
- Status: partial — all 11 Python files are ported (13 classes) with every
  method; the `todo!()` seams are the ones listed below (the KPI-free set:
  the portal.utils validators, the HMAC crates, the uuid crate, the qweb
  callable values, and the sign-token body).

## Ported
- ir_http.rs (entry): the `defs()` of the 11 submodules in the import order
  of the Python `models/__init__.py`.
- ir_http/ir_http.rs: `IrHttp` (pure `_inherit = 'ir.http'` extension,
  abstract) — `@classmethod _get_translation_frontend_modules_name`
  (`super() + ['portal']`) and `@api.model get_frontend_session_info`
  (super, `request.session.uid`, `tour_enabled`, `web_tour.tour
  .get_current_tour()`; the request read through `odoo_http::root
  ::request_opt()` with the unbound case made an internal error, like the
  base addon's `ir_http.rs::request_of`).
- ir_http/ir_ui_view.rs: `IrUiView` extension with the `customize_show`
  boolean field.
- ir_http/ir_qweb.rs: `IrQweb` extension — `_prepare_environment(values)`
  (super recordset, the `minimal_qcontext` branch, the context setdefault
  loop; the two callable entries go through `update_callable_values`, a
  todo).
- ir_http/mail_thread.rs: `MailThread` extension — the
  `_mail_post_token_field = 'access_token'` class attribute as an associated
  constant, `_notify_get_recipients_groups` (super groups, the empty-self and
  non-portal short circuits, the `_mail_get_partners` customer, the sudo
  `_portal_ensure_token`, the `_sign_token`/signup params, the
  `_notify_get_action_link('view', **params)`, the `portal_customer` group
  prepended, the `portal` group activation), `_sign_token` (the
  missing-field NotImplementedError, the empty-token short circuit, the
  `(dbname, token, pid)` tuple), `@api.model _build_sign_token`
  (`database.secret` + HMAC of `repr(token)` through `Value::py_repr`),
  `_portal_get_parent_hash_token` (False), `@api.model
  _get_allowed_access_params` (`super() | {'hash', 'pid', 'token'}`),
  `@api.model _get_thread_with_access` (super first, then the
  portal.utils-validated sudo thread, else empty), plus the local
  `(name, func, data)` group helpers matching the mail addon's `Value`
  convention (mail_thread_5/notify.rs).
- ir_http/mail_message.rs: `MailMessage` extension —
  `_compute_is_current_user_or_guest_author` (super, the `portal_data`
  context dict, the author/model/res_id match setting
  `is_current_user_or_guest_author`), `portal_message_format`
  (`check_access('read')` then the private format),
  `_portal_get_default_format_properties_names` (the 14-name set literal,
  `PORTAL_FORMAT_PROPERTIES`), `_portal_message_format` (the full body: the
  attachment_ids removal and the sudo attachment read of the 9 fields, the
  per-message `_portal_message_format_attachments` calls keyed by message id,
  `_read_format` of the known fields, the `mail.mt_note` xmlid, the
  `["markup", body]` rewrite, the `attachment_ids` `{}` default, the
  `is_message_subtype_note` subtype check, `published_date_str` through
  `odoo_orm::lang::format_datetime`, the odoo.tools.groupby aggregation of
  the sudo `reaction_ids` by content (first-occurrence order) with the
  unioned reactions and the guest/partner lists, the `author_id` dict with
  `_get_avatar_128_access_token` or False, the `thread` dict with the
  `isinstance(env[model], pool['mail.thread'])` ancestry check, and the
  `linked_message_ids - self` tail with `_record_by_message` and the
  sudo `display_name`), `_portal_message_format_attachments` (the safari
  user-agent check through `odoo_tools::useragents`, the video mimetype
  override, the ir.attachment browsed from the values id, the raw/thumbnail
  tokens and the ownership token for the current author).
- ir_http/portal_mixin.rs: `PortalMixin` (`portal.mixin`, abstract) — the
  three fields (access_url compute, access_token with
  `search='_search_access_token'` and copy=False, access_warning compute),
  `_search_access_token` (the NotImplemented internal error for operators
  other than in/not in, the domain), the two default computes, the
  `_portal_ensure_token` write-through-uuid, `_get_share_url` (the redirect
  model/res_id params, the `hasattr`-guarded access_token with
  check_access, the pid/sign_token, the signup auth params, the
  `'/mail/view' if redirect else access_url` + `?` + `url_encode` through
  `odoo_http::requestlib::url_encode`), `_get_access_action` (the full
  AccessError ladder over `access_uid` / `with_user` / `user.share` /
  `force_website`, the two act_url dicts, both super tails), `@api.model
  action_share` (`_for_xml_id`, the context merge over
  `const_eval(action['context'])`), `get_portal_url` (the exact query-param
  assembly with `lstrip('&')`).
- ir_http/res_config_settings.rs: the transient `res.config.settings`
  extension with `portal_allow_api_keys`.
- ir_http/res_country.rs: `ResCountry` extension — `_is_zip_before_city`,
  `_get_address_fields`, `_get_address_format_fields_mapping`,
  `_get_cities_data` (the `Domain("country_id", "=", id)` /
  `Domain.AND` cities search_read with `load=''`),
  `@api.model _get_cities_fields_to_fetch`, `_get_partner_city_field`,
  `_enforce_city_choice` (the BR/CL/PE/CO/TW gate, `enforce_cities`, the
  res.city search_count limit 1), `_get_vat_label`.
- ir_http/res_partner.rs: `ResPartner` extension — all 14 methods:
  `@api.model _get_frontend_writable_fields` (the 13-name set),
  `_can_edit_country`, `_has_confirmed_documents`, `_is_main_contact` (the
  filtered contact-type children and the triple condition),
  `_can_be_edited_by_current_customer` (the `_search` child_of query and the
  id membership through `get_result_ids`), `@api.model _get_current_partner`,
  `_get_delivery_address_domain` (the Domain built from the legacy list and
  returned as legacy), `_check_billing_address` / `_check_delivery_address`
  (`all(read(mandatory)[0].values())`), `_get_required_address_fields`, the
  two mandatory-field setters over the shared `{name, email}` base,
  `_needs_address`, `_get_mandatory_address_fields` (the city field of the
  country, `state_required`, `zip_applicability == 'required'`).
- ir_http/res_users_apikeys_description.rs: the transient extension with
  `check_access_make_key` (the super call, the `except AccessError` branch
  with the `portal.allow_api_keys` parameter, the `_is_portal` pass, the
  AccessError raise, the re-raise).
- ir_http/portal_entry.rs: `PortalEntry` (`portal.entry`, `_order =
  "sequence, id"`) — the 9 fields with their defaults (the Python string
  `"999"` default of `sequence` kept as the literal) and
  `_filter_visible_portal_cards` (the filtered is_config_card /
  placeholder_count lambda).
- Tests (20, all passing): the defs() order/metas of the 11 classes, the
  per-file extension shapes (fields, method orders, decorators), the group
  Value round trip and its 3-element shape, the ret_value falsy convention,
  the default portal-format property names, the safari-less-request
  behavior, the address-format mapping table, the zip-before-city
  comparisons, the cities domain shapes, the frontend-writable fields, the
  set-union order and the country-of id mapping.

## Not ported (todo!() in code)
- mail_thread.rs `_build_sign_token` → `hmac_sha256_hexdigest`
  (mail_thread.py:82) — needs the `hmac` / `sha2` / `hex` crates (workspace
  crates, not in the portal crate manifest); `repr(token)` is already
  computed faithfully through `Value::py_repr`.
- portal_mixin.rs `_portal_ensure_token` → `uuid4_str` (portal_mixin.py:38)
  — needs the `uuid` crate (workspace crate) for `str(uuid.uuid4())`.
- mail_thread.rs `_get_thread_with_access` → `validate_thread_with_hash_pid`
  / `validate_thread_with_token` (mail_thread.py:102) —
  `odoo/addons/portal/utils.py` is unit portal-tls-utils (already committed
  as `crates/addons/portal/src/utils.rs`, not in this unit crate).
- ir_qweb.rs `_prepare_environment` → `update_callable_values`
  (ir_qweb.py:19) — `values.update(is_html_empty=..., frontend_languages=
  lazy(...))`: the QWeb helper callable and the `lazy` object cannot cross
  the `Value` dict of a dynamic call; needs the ir.qweb render-values
  convention.

## Dropped (no Rust equivalent needed)
- The `@classmethod` decorators of `_get_translation_frontend_modules_name`
  — registered as `.model()` methods (the base addon's convention for
  classmethods).
- The `_()` translation calls — the English text.
- `from odoo.http import request` (ir_http.py, mail_message.py) — the port
  reads `odoo_http::root::request_opt()`.

## Deviations from the Python behaviour
- `portal_data` context convention: the Python puts recordsets
  (`portal_partner`, `portal_thread`) in the context dict; the port carries
  them as ids plus a `portal_thread_model` entry (a recordset cannot carry
  its `_name` through an id). `isinstance(portal_partner,
  pool['res.partner'])` becomes the id-presence check;
  `isinstance(portal_thread, pool['mail.thread'])` becomes the ancestry of
  `portal_thread_model` (`registry.descendants('mail.thread', ['inherit'])`
  + `mail.thread` itself). The portal controllers building `portal_data`
  (unit portal-ctl-mail) must carry the new key.
- `_notify_get_recipients_groups`: the `portal_customer` filter lambda
  travels as the `"portal_customer"` predicate token and the matched partner
  id as the reserved `portal_customer_id` entry of the group data — the mail
  addon's `GroupFunc` (mail-mdl-mail_thread_5) needs a matching variant
  reading that entry (its four default tokens error on unknown names today).
- The Python sets (`properties_names`, the mandatory-field sets,
  `_get_allowed_access_params`) travel as arrays in first-occurrence order
  instead of Python's arbitrary set order.
- `safari = request and request.httprequest.user_agent and ...` reads no
  user agent outside a request (false) instead of raising on the unbound
  proxy; the UA classification is the vendored werkzeug parser
  (`odoo_tools::useragents`), the same behavior as werkzeug's.
- `_prepare_environment(values)` mutates the caller's dict in place in
  Python; through the port's dynamic call the mutated copy stays local (the
  recordset is the only thing that crosses back) — the ir.qweb caller
  convention has to decide how render values travel (see the todo above).
- `country_sudo` parameters of the res.partner mandatory-field methods cross
  as the country id, so the sudo flag the caller put on the recordset does
  not survive; the port browses the id on the caller's environment (the
  fields read are public).
- `_get_access_action`'s second `check_access` distinguishes the
  `AccessError` arm and lets any other error propagate, like the Python
  `except exceptions.AccessError` scoping.
- `search_count(..., limit=1)` of `_enforce_city_choice` uses the port's
  typed `search_count` (the Python passes `limit=1` the same way).

## Dependencies added
- none by this unit's code; the seams above need `hmac`, `sha2`, `hex` and
  `uuid` (all `[workspace.dependencies]` crates) added to
  `crates/addons/portal/Cargo.toml` by the integrator.

## For the integrator
- Add `hmac`, `sha2`, `hex`, `uuid` to the portal crate manifest, then fill
  `hmac_sha256_hexdigest` (mail_thread.rs,
  `Hmac::<Sha256>::new_from_slice(secret).update(repr).hexdigest()`) and
  `uuid4_str` (`uuid::Uuid::new_v4().to_string()`).
- Replace the two `validate_thread_with_*` todos with
  `odoo_addon_portal::utils::validate_thread_with_hash_pid` /
  `::validate_thread_with_token` (unit portal-tls-utils).
- Fill `update_callable_values` once the ir.qweb render values can carry the
  `is_html_empty` helper and the `lazy` `frontend_languages` (the two
  entries, then the setdefault loop keeps its current order).
- The mail addon's `GroupFunc` (mail-mdl-mail_thread_5, `notify.rs`) needs a
  `PortalCustomer` variant matching `recipient['id'] ==
  group_data['portal_customer_id']` for the `"portal_customer"` token this
  unit emits.
- The portal controllers building `portal_data` (unit portal-ctl-mail) must
  put `portal_thread_model` in the context dict (see Deviations).
- `_get_translation_frontend_modules_name` calls `super()`; the chain entry
  belongs to http_routing's `ir.http` port (not committed yet) — reachable
  once that lands.
