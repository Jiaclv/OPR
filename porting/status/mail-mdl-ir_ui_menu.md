# mail-mdl-ir_ui_menu
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/ir_ui_menu.rs` + `ir_ui_menu/` submodules)
- Source: mail/models: ir_ui_menu.py (63), ir_ui_view.py (15), ir_websocket.py (100), kpi_provider.py (43), mail_activity.py (1089)
- Status: complete (see the todo!() list below)

## Ported
- ir_ui_menu.rs: the unit entry — module declarations, the dynamic-call helpers
  (`ids_of_value`, `ret_value`, `ret_records`, `value_of_records`, `records_of_value`),
  `defs()` in Python file order, entry tests.
- ir_ui_menu/ir_ui_menu.rs: `IrUiMenu` (`_inherit = 'ir.ui.menu'`) with
  `_get_best_backend_root_menu_id_for_model` (the `contextlib.suppress(AccessError)`
  becomes a match on the error type).
- ir_ui_menu/ir_ui_view.rs: `IrUiView` (`_inherit = 'ir.ui.view'`) — the `type` /
  `technical_usage` fields carry only their `selection_add` (the composition keeps the
  base selection and applies the add) — plus `_is_qweb_based_view` (short-circuit
  `or` kept) and `_get_view_info` (dict union, right operand wins).
- ir_ui_menu/ir_websocket.rs: `IrWebsocket` (`_inherit = 'ir.websocket'`, abstract) —
  `PRESENCE_CHANNEL_PREFIX`, `PRESENCE_CHANNEL_REGEX`, `_serve_ir_websocket`,
  `_subscribe` (todo, see below), `_update_mail_presence`, `_build_bus_channel_list`
  (presence channels decoded with the regex; the `(record, "presence")` channels
  travel as `[[model, [ids]], "presence"]`), `_on_websocket_closed`.
- ir_ui_menu/kpi_provider.rs: `KpiProvider` (`_inherit = 'kpi.provider'`) —
  `get_mail_activities_kpi_summary` (via the inherent `_read_group`, whose relational
  groupby values are ids) and `get_kpi_summary` (super + extend).
- ir_ui_menu/mail_activity.rs: the `MailActivity` model description — meta (order,
  rec_name, the two `models.Constraint`, the `models.Index`), all 31 fields in
  declaration order (the four `res_access_*` lambdas become named methods), and:
  `default_get` (in mail_activity_crud), `_default_activity_type`,
  `_default_activity_type_for_model`, `_compute_state_from_date`,
  `_get_todo_activities_by_user`, `_classify_by_model`, `_gc_delete_old_overdue_activities`,
  `_get_activity_done_message_extra_values`.
- ir_ui_menu/mail_activity_computes.rs: `_compute_date_done`, `_compute_res_name`,
  `_compute_state`, `_compute_phone`, `_get_phone_numbers_by_activity`,
  `_get_phone_number_from_record`, `_compute_can_write`, `_compute_date_deadline`,
  `_compute_note`, `_compute_summary`, `_compute_user_id`, `_compute_role_id`,
  `_compute_display_name`.
- ir_ui_menu/mail_activity_access.rs: the local ports of the ir_attachment.py helpers
  mail_activity.py imports (`condition_values`, `allow_sudo_search`,
  `condition_triple`), the mail_message.py constants (`MAX_COMODELS_FOR_DOMAIN`,
  `MAX_SEARCH_LIMIT`), `DocIdsByModel`, `_compute_res_access` (+ the four
  operation-bound wrappers), `_make_access_error_message`, the `_search` override
  (returns `query.to_token()`) and `_search_res_access` (+ four wrappers).
- ir_ui_menu/mail_activity_crud.rs: `default_get`, `create` (`@api.model_create_multi`),
  `write`, `unlink` — all with their bus notifications and subscriptions.
- ir_ui_menu/mail_activity_actions.rs: `action_notify`, `action_done`,
  `action_done_redirect_to_other` (tail is todo), `action_feedback`,
  `action_done_schedule_next`, `action_feedback_schedule_next`, `_action_done`,
  `action_close_dialog`, `action_open_document`, the four `action_reschedule_*`,
  `_store_activity_fields` (todo), `get_activity_data`.
- Tests: 26 unit tests (constants, metas, field/method tables, the presence regex,
  the identifier normalization, the view-info union through a two-step method chain,
  `condition_triple` / `condition_values` / `allow_sudo_search` on a null-cursor
  fixture, the group-key round trip, the `relativedelta(weeks=1, weekday=MO(-1))`
  behavior, recordset ↔ value round trips). `u.cmd mail-mdl-ir_ui_menu test`: 26 passed.

## Not ported (todo!() in code)
- `IrWebsocket._subscribe` — ir_websocket.py:32: the whole body is the
  `@add_guest_to_context` decorator (mail/tools/discuss.py:26), which needs the
  websocket request (`wsrequest`, bus addon) and `mail.guest._get_guest_from_token`;
  the port's http layer has no websocket request yet (mail tools + bus units).
- `MailActivity._store_activity_fields` — mail_activity.py:871: needs
  `mail.tools.discuss.Store.FieldList` (mail tools unit), like the
  `_store_follower_fields` port of unit mail-mdl-mail_followers.
- `MailActivity.action_done_redirect_to_other` (tail) — mail_activity.py:694:
  `ast.literal_eval` is not ported in odoo-tools; the method runs `action_done` and
  `_for_xml_id` first, then stops at the `literal_eval` of the action context.
- `exists_in_cache` stub (mail_activity_access.rs) — mail_message.py:44, called from
  mail_activity.py:476: the canonical port lives in `models/mail_message.rs`
  (unit mail-mdl-mail_message); the unit crates do not see each other.
- `_find_allowed_doc_ids` stub (mail_activity_access.rs) — mail_message.py:66, called
  from mail_activity.py:313 — idem (unit mail-mdl-mail_message).

## Dropped (no Rust equivalent needed)
- `_valid_field_parameter` (mail_activity.py:36) — the port's `ModelDef` has no
  per-model parameter-validation hook; the extra `allow_sudo_search` parameter is
  carried by `ALLOW_SUDO_SEARCH_FIELDS` (the same convention as the ir.attachment
  port of base-ir-attachment).
- `_access_domain_heavy = True` (mail_activity.py:34) — no slot in `ModelMeta`
  (the base ir.attachment port drops it the same way).
- `is_html_empty` in `action_notify`'s `tpl_base_values` (mail_activity.py:636) —
  a function cannot travel in a `Value`; the `ir.qweb._render` call receives the
  model description and the author only.
- `with_prefetch` prefetch hints (mail_activity.py:664) — the port's
  `with_prefetch` keeps the recordset unchanged (documented in the ORM); the calls
  stay in the code for correspondence.

## Deviations from the Python behaviour
- Recordset-keyed dicts become typed structures internally; their registered forms
  return id-based `Value` shapes: `_classify_by_model` →
  `{model: {"activities": [model, [ids]], "record_ids": [ids]}}`,
  `_get_todo_activities_by_user` → pairs of `[user as [model, [ids]], activities
  as [model, [ids]]]`, `_get_phone_numbers_by_activity` → `[activity_id, phone]` pairs.
- Recordsets travelling through dynamic calls are encoded `[model, [ids]]`
  (`value_of_records` / `records_of_value`); `_get_current_persona`'s pair is decoded
  as `[[model, [ids]], [model, [ids]]]` (wire format to be confirmed with the unit
  porting `res.users`, see For the integrator).
- `_update_mail_presence` is ported without its `@add_guest_to_context` decorator:
  the guest is not put in the context, so a guest persona is only found when the
  caller already set it; logged-in users are unaffected (`_subscribe`, whose body is
  only the decorator, is a todo).
- `mail.guest._cookie_name` is the literal `"dgid"` (a class attribute of another
  unit's model, discuss/mail_guest.py:23).
- Recordset inequality/membership (`act.user_id != self.env.user`,
  `partner in readable_user_partners`) is compared by model + ids; Python also
  compares environments.
- `super()._search(...)` inside the `_search` override calls the inherent
  `Records::_search` (the BaseModel implementation), like the base ir.attachment
  port; a lower-level `_search` override of `mail.activity` would not be seen.
- `_search_res_access` with `domain_operator != 'in'` raises an internal error where
  Python returns `NotImplemented`.
- The `search_domain` context value is accepted as a legacy list domain (Python
  requires an actual `Domain` object) — the same convention as the base
  ir.attachment port.
- `condition_values` / `allow_sudo_search` / `MAX_COMODELS_FOR_DOMAIN` /
  `MAX_SEARCH_LIMIT` / `DocIdsByModel` are ported locally (the Python imports them
  from base/models/ir_attachment.py and models/mail_message.py); they mirror the
  Python text. Parallel ports exist in base-ir-attachment and mail-mdl-mail_message.
- The falsy edge cases Python crashes on keep raising instead of returning values:
  `_compute_state_from_date(False, ...)` (TypeError), a falsy
  `mail.activity.type.name` in the KPI identifiers (`AttributeError`), a KeyError
  for an unset activity type group in `get_mail_activities_kpi_summary`.

## Dependencies added
- none (serde_json, chrono, regex come from the crate's existing dependency list).

## For the integrator
- Replace the two stub bodies in `mail_activity_access.rs` (`exists_in_cache`,
  `find_allowed_doc_ids`) with the shared implementations from
  `models/mail_message.rs`, and dedupe `MAX_COMODELS_FOR_DOMAIN` /
  `MAX_SEARCH_LIMIT` / `DocIdsByModel` / `condition_values` / `allow_sudo_search` /
  `condition_triple` — the base ir_attachment port has parallel copies; the natural
  home is odoo_orm (or a shared helper module) since both addons import the Python
  originals from ir_attachment.py.
- Wrap `_subscribe` and `_update_mail_presence` with `add_guest_to_context` when the
  mail tools unit lands (the decorator needs the websocket request + the mail.guest
  methods).
- Give `_store_activity_fields` its `Store.FieldList` body when the mail tools unit
  lands.
- Finish `action_done_redirect_to_other` (the `action['context']` build and the
  `res.users._get_activity_groups` recompute) when `ast.literal_eval` exists in
  odoo-tools.
- Confirm the `_get_current_persona` wire format
  (`[[model, [ids]], [model, [ids]]]`) with the unit porting `res.users`
  (mail-mdl-res_role) and adapt `current_persona()` in ir_websocket.rs if needed.
- `mail.guest._cookie_name` is the literal `"dgid"`; route it through the mail.guest
  unit if it exposes the attribute.
- The `_build_bus_channel_list` channel encoding (`[[model, [ids]], "presence"]`)
  must match whatever the bus addon port decides for `_build_bus_channel_list`.
- Environmental note: this unit's vendored odoo-http snapshot (deps/) was one commit
  behind the live `odoo` crate (`OdooError::UnlinkBlockedError` made
  `exception_module_name` non-exhaustive and broke the whole unit build). I synced
  the single committed arm into
  `porting/tmp/units/mail-mdl-ir_ui_menu/deps/odoo-http/snapshot/.../dispatcher.rs`
  (a generated, per-unit, not-committed copy); regenerating the unit crates brings
  the fresh snapshot anyway.
