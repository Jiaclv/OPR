# mail-mdl-mail_message_2
- Crate: odoo_addon_mail (`crates/addons/mail`)
- Source: `addons/mail/models/mail_message.py` lines 100-1600 (the `MailMessage` class)
- Status: partial (every symbol of the range is registered with its decorator
  metadata; the remaining `todo!()` bodies are the `mail.tools.discuss` `Store`
  builders and the `_find_allowed_doc_ids` cross-unit call — see below)

## Ported
- `mail_message_2.rs` (entry): `MailMessage` (`ModelMeta::new("mail.message")` with
  `_inherit = ["bus.listener.mixin"]` through the struct-update form, `_description`,
  `_order = 'id desc'`, `_rec_name = 'subject'`, the class-level
  `models.Index` attributes `_model_res_id_idx` / `_model_res_id_id_idx` on the
  meta), all 51 fields of lines 176-323 in file order — the 19 fields Python
  declares with `allow_sudo_search=True` (mail_message.py:177/195/196/198/199/226/
  240/249/252/255/257/264/266/278/280/284/289/297/308) carry
  `FieldDef::allow_sudo_search` — the registration of all 58 methods of the
  range (the lambda-bound `compute=`/`search=` of the `res_access_*` fields as
  per-field named methods), the shared dynamic-call helpers (`ret_value`,
  `ret_records`, `ids_of_value`, `rec_ids_value`, `ids_value_list`, `leaf`,
  `object_of`, `recs_of_value`, `records_ids_eq`, `html_escape_no_quotes`),
  the transcribed `ir_attachment` helpers (`allow_sudo_search`,
  `condition_values`, `condition_triple`, `condition_field_exprs` — see
  Deviations), `defs()`, tests (meta/fields/methods correspondence, the
  `allow_sudo_search` flags of the 19 fields, the flag-driven field filter,
  the condition-walk alignment, `condition_values` extraction, the plumbing
  helpers).
- `mail_message_2/computes.rs`: `default_get` (super + `_message_compute_author`),
  `_compute_preview` (`html_to_inner_content` + `textwrap_shorten`, a faithful
  port of the `textwrap.shorten(plaintext, 190)` stdlib call, with tests against
  the probed Python behaviours), `_compute_linked_message_ids` (the
  `o_message_redirect` anchors are extracted by walking the parsed body — the
  XPath of the Python source — then the sudo(False) search + per-message
  filtering), `_compute_record_name` (`_record_by_message` + the MissingError
  catch), `_compute_is_current_user_or_guest_author` (guest from context,
  `records_ids_eq` for the Python `==`), `_compute_needaction`,
  `_search_needaction` (the notification `_search` token as the leaf value),
  `_compute_has_error` / `_search_has_error`, `_compute_is_bookmarked` /
  `_search_is_bookmarked`, `_compute_has_poll`, `compute_res_access`,
  `_search_res_access` in full (the context `search_domain` with the
  `allow_sudo_search` condition filter, the share domain, the
  `condition_values('model', domain)` / MAX_COMODELS_FOR_DOMAIN branch with the
  `super()._search(order='id', bypass_access=True)` query and the
  `('id', 'any!', query)` fallback, the per-comodel operation pairs with the
  `_access_domain` rules and the `res_id 'any!'` codomains, the final OR of
  the author / creator / recipients / codomains leaves) and
  `_get_search_domain_share` (`SHARE_DOMAIN` transcribed from unit
  mail-mdl-mail_message), the four `_compute_res_access_*` and four
  `_search_res_access_*` lambda wrappers, tests.
- `mail_message_2/search.rs`: `_search` in full — the domain optimization, the
  two early `super()` paths (su/bypass_access/false domain with
  `bypass_access=True`, then the `condition_values('model', domain)` /
  MAX_COMODELS_FOR_DOMAIN / `allow_sudo_search(order)` branch with the caller
  flags), the `_generating_sql_for_fields` ValueError, the `_active_name`
  / `active_test=False` extension, the `'model nulls first, id'` default order,
  the `base_domain` construction (per-condition `allow_sudo_search` decisions
  through `condition_field_exprs`, the `base_domain == domain` → TRUE drop),
  the IN_MAX batching loop (`super()._search` per batch, `browse(query)` via
  the result ids, `_filtered_access('read').filtered(domain)`, the offset/limit
  window) and the `_as_query(ordered)` result;
  `_filter_accessible_from_query` (flushes, the LEFT JOINs on the
  partner/cc/notification rels, the `bool_or` notified select, the row fetch,
  the MAX_SEARCH_LIMIT guard, the author / creator / recipients conditions and
  the document map) up to the `_find_allowed_doc_ids` call,
  `_make_access_error_message` (the AccessError text with description, ids[:6],
  uid, then the super raise), `_get_with_access` (admin shortcut, allowed-param
  check with the `_logger.warning`, has_access, the thread operation loop with
  `_get_thread_with_access`), tests.
- `mail_message_2/crud.rs`: `create` (the non-internal-user guard and context
  cleanup, `_message_compute_author` email_from, `_get_message_id` /
  `_get_reply_to`, the attachment_ids cleanup, the embedded base64 image
  extraction through `IMAGE_DATAURL`: the payload is probed with the same
  decode the create runs (`fields_binary::base64_decode`, line breaks ignored
  like Python's `base64.b64decode` validate=False) — a decode error is the
  `binascii.Error` branch (the same `_logger.warning` and the bare quote as
  the replacement), the other create errors propagate; the `(4, id)` command
  accumulation, the `/web/image/...?access_token=` rewrite, the post-create
  attachment ownership check with the command whitelist and
  `check_access('read')`, the `_invalidate_documents` filter), `write`
  (author/email_from pop for non-internal users, the model/res_id/message_type
  administrator guard, the two `_invalidate_documents` calls), `unlink`
  (attachment cascade with the res_id test, the per-partner bus notification
  of the deletion, the super call), `export_data` (is_admin guard),
  `action_open_document`, tests.
- `mail_message_2/discuss.rs`: `mark_all_as_read` (the domain branch, the
  notification search_fetch/write and the `_bus_send` payload),
  `set_message_done`, `mark_as_unread` (search + write, then `todo!` at the
  Store), `_message_fetch` (the thread filter, the four search filters through
  `_xmlid_to_res_id`, the search_term any!/ilike domain with
  `html.escape(quote=False)`, the around/before/after windows and the sorted
  results — the recordset result travels as its ids, contract §14),
  `_get_tracking_values_domain` (the eight ilike leaves, the float range with
  the 1e-9 epsilon and the integer equality, the Python falsy-0.0 rule; tests
  against the probed Python behaviours), `_message_reaction` (the search /
  create / unlink flow and the `_bus_send_reaction_group` call, `todo!` at the
  store part), `_bus_send_reaction_group` (`todo!`, Store).
- `mail_message_2/store.rs`: `_store_extra_fields` (the Python body is `pass`,
  so the registered body is empty), `_bus_channels`, `_notify_message_notification_update`
  (the per-record access check with the MissingError continue, the
  messages-per-partner accumulation with the author user check), `todo!` at the
  Store loop, and the registered `_store_reaction_group_fields`,
  `_store_message_fields`, `_store_message_link_previews_fields`,
  `_store_author_dynamic_fields`, `_store_partner_name_dynamic_fields`,
  `_store_attachment_dynamic_fields`, `_store_linked_messages_fields`,
  `_store_notification_fields` (bodies `todo!()`, docstrings kept).
- `mail_message_2/tools.rs`: `_filter_empty`, `_get_empty_domain`,
  `_get_reply_to` (the eager `default_get` calls, the thread test, the
  `_notify_get_reply_to` dict lookup keyed `res_id or False`),
  `_get_message_id` (the three `generate_tracking_message_id` shapes and the
  `%(res_id)s-%(model)s` formatting), `_is_thread_message` (impl + registered
  form), `_invalidate_documents` (the flush, the per-model res_id collection
  and the `issubclass(pool[m], pool['mail.thread'])` check through
  `descendants_of(registry, ['mail.thread'], ['_inherit'])`),
  `_records_by_model_name` / `_record_by_message` (impls + registered id forms),
  tests.

## Not ported (todo!() in code)
- `search.rs::filter_accessible_from_query_impl` — mail_message.py:718: calls
  the module-level `_find_allowed_doc_ids` of unit mail-mdl-mail_message; the
  parent-condition block (lines 724-755) and the final difference (line 757)
  resume at that call site.
- `discuss.rs::mark_as_unread` — mail_message.py:1005,
  `discuss.rs::_message_reaction` — mail_message.py:1130, and
  `discuss.rs::_bus_send_reaction_group` — mail_message.py:1135, and
  `store.rs::_notify_message_notification_update` — mail_message.py:1501, and
  the eight registered `_store_*` methods (mail_message.py:1138, 1208, 1418,
  1431, 1434, 1437, 1441, 1460): they build the field list of
  `odoo/addons/mail/tools/discuss.py::Store`, which has no Rust port yet.

## Dropped (no Rust equivalent needed)
- `_valid_field_parameter` (mail_message.py:159) — the registry composition
  folds the check into `FieldDef::valid_field_parameter` (orm fields.rs); the
  mail override never runs in the port.
- `_access_domain_heavy = True` (mail_message.py:157) — a class attribute with
  no `ModelMeta` slot (kept in the entry-file header for the integrator).

## Deviations from the Python behaviour
- The `compute=`/`search=` lambdas of the four `res_access_*` fields bind the
  operation as an extra argument; the port's field machinery resolves compute
  and search specs by name, so each field carries a synthetic named method
  (`_compute_res_access_read`, `_search_res_access_read`, ...) calling the real
  `_compute_res_access` / `_search_res_access` with the bound operation.
- `Records` equality includes the environment (contract §6) while Python
  compares ids as a set; the cross-environment comparisons
  (`message.author_id == user.partner_id`, the `messages_by_partner` /
  `record_by_message` keys) go through the `records_ids_eq` helper.
- `_message_fetch` / `_is_thread_message` read the thread model from a
  `thread_model` keyword next to the `thread` ids: the port's dynamic calls
  carry recordsets as ids only (callers must pass both — flagged for the
  integrator).
- `_message_fetch` returns `{"messages": [ids]}` — a `Records` cannot travel in
  a `Value` (contract §14).
- `_records_by_model_name` / `_record_by_message` drop the `_prefetch_ids`
  bookkeeping (`Records::with_prefetch` is the identity in the port) and the
  registered forms return `{model: [ids]}` / `{message_id: record_ids}`.
- `ir_attachment.allow_sudo_search` / `condition_values` are transcribed as the
  entry-file helpers (`allow_sudo_search`, `condition_values`, plus
  `condition_triple` and the `condition_field_exprs` walk): the generated unit
  crate has no `odoo_addon_base` dependency, and its `odoo-orm` shim is a
  second crate instance of the same package (the base crate compiles the real
  `odoo-orm`), so the base crate cannot be a unit dependency at all — the
  transcriptions carry the exact signatures of the base functions and an
  INTEGRATION note each. `_search`'s `base_domain` construction and
  `_search_res_access`'s `field_expr == 'model'` filter pre-compute the
  per-condition decisions through `condition_field_exprs` (the legacy leaves
  and the conditions are the same pre-order walk), because the closure of
  `Domain::map_conditions` cannot read the crate-private `DomainCondition`
  fields from an addon crate.
- `Records` equality, `_message_fetch`'s ids shape and the `NotImplemented`
  returns (`_search_needaction`, `_search_has_error`, `_search_is_bookmarked`,
  `_search_res_access`) become internal errors carrying the Python exception
  name — the domain machinery treats the failure of a search method as its
  fallback signal, like the Python `except NotImplementedError` path.
- `_notify_get_reply_to`'s result dict is keyed by the decimal form of the
  res_ids and `"false"` (the port's `Object` keys are strings).
- `textwrap.shorten` is ported as the local `textwrap_shorten` helper (the
  whitespace collapse + greedy prefix + `' [...]'` placeholder, probed against
  the CPython implementation); a width below the placeholder raises the
  internal `ValueError`.
- `env.cr.execute(sql)` / `execute_query` run the same SQL text; the row dicts
  of `_filter_accessible_from_query` are kept as an ordered `Vec<Object>` (the
  Python dict keyed by id, pops included).

## Dependencies added
- None by this unit. `base64 = { workspace = true }` was added to the mail
  crate at HEAD (the lead) — the binascii probe uses the public
  `odoo_orm::fields_binary::base64_decode` (the decode the create runs), so
  the unit does not use the crate directly.

## For the integrator
- Point the local transcriptions back to their owners once the units are
  merged: `computes.rs::share_domain`, `computes.rs::MAX_COMODELS_FOR_DOMAIN`,
  `search.rs::MAX_SEARCH_LIMIT`, `search.rs::LOGGER_NAME`,
  `discuss.rs::MESSAGE_SEARCH_FILTERS` and `crud.rs::IMAGE_DATAURL` →
  `crate::models::mail_message::{...}` (unit mail-mdl-mail_message); the
  entry-file `allow_sudo_search` / `condition_values` / `condition_triple` →
  `odoo_addon_base::models::ir_attachment::{allow_sudo_search,
  condition_values}` (drop `condition_field_exprs` if the ORM ever exposes the
  `DomainCondition` fields publicly).
- Replace the `_find_allowed_doc_ids` call of
  `search.rs::filter_accessible_from_query_impl` with
  `crate::models::mail_message::find_allowed_doc_ids` and re-append the
  parent-condition block (mail_message.py:724-757).
- The `_mail_get_operation_for_mail_message_operation` dynamic-call contract:
  the pairs travel as `[[legacy_domain, operation], ...]` — the models.py /
  mail_thread.py / discuss units must follow it.
- The `_search_res_access` branch `super()._search(domain, order='id',
  bypass_access=True)` is the dynamic `_search` call (the override returns the
  base implementation directly through its `bypass_access` early return);
  `_search_res_access` reads the thread of the caller through the registered
  `_search` chain.
- The Store-dependent methods need `mail/tools/discuss.py` ported (a `Store`
  type with `FieldList`, `res.many` / `res.one` / `res.attr` / `res.extend` /
  `res.from_method`, `LazyValue`, ...); the registered bodies are the
  reassembly points.
- `MailMessage` (models/mail_message_2.rs + mail_message_2/ submodules) is
  already wired into `models.rs` (`pub mod mail_message_2;` + `defs()`).
