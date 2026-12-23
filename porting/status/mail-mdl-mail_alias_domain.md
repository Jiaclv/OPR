# mail-mdl-mail_alias_domain
- Crate: odoo_addon_mail (`crates/addons/mail`)
- Source: `addons/mail/models/mail_alias_domain.py (272)`, `mail_alias_mixin.py (50)`,
  `mail_alias_mixin_optional.py (209)`, `mail_blacklist.py (113)`, `mail_call_artifact.py (161)`,
  `mail_canned_response.py (90)`, `mail_composer_mixin.py (208)`
- Status: complete (2 methods `todo!()` for the discuss `Store` dependency)

## Ported
- `models/mail_alias_domain.rs`: the unit entry — one submodule per Python file, the shared
  dynamic-call helpers (`db_id`, `ret_value`, `ret_records`, `ids_of_value`, `rec_ids_value`,
  `id_or_false`, `call_value`, `vals_list_value`, `record_companies`), `defs()` in Python file
  order, tests.
- `models/mail_alias_domain/alias_domain.rs`: `MailAliasDomain` (`mail.alias.domain`) — meta
  (`_order = 'sequence ASC, id ASC'`, the two `models.Constraint`), the 9 fields,
  `_compute_bounce_email`, `_compute_catchall_email`, `_compute_default_from_email`,
  `_check_bounce_catchall_uniqueness`, `_check_name`, `create` (sanitize + super + first-init
  population of companies/aliases), `write`, `_check_default_from_not_used_by_users`,
  `_sanitize_configuration`, `_find_aliases`, `_migrate_icp_to_domain`.
- `models/mail_alias_domain/alias_mixin.rs`: `MailAliasMixin` (`mail.alias.mixin`) — meta
  (`_inherit = ['mail.alias.mixin.optional']`, `_inherits = {'mail.alias': 'alias_id'}`,
  abstract), `alias_id`, `_require_new_alias`, `_init_column_alias_id`.
- `models/mail_alias_domain/alias_mixin_optional.rs`: `MailAliasMixinOptional`
  (`mail.alias.mixin.optional`) — meta, the 6 fields, `ALIAS_WRITEABLE_FIELDS`,
  `_compute_alias_email`, `_search_alias_email`, `create` (alias creation with company
  prefetch), `write` (missing-alias creation, writable-field split, domain sync),
  `unlink` (cascade delete of aliases), `copy_data` (drop non-writable alias fields),
  `_require_new_alias`, `_alias_get_alias_domain_id`, `_alias_get_creation_values`,
  `_alias_filter_fields`.
- `models/mail_alias_domain/blacklist.rs`: `MailBlacklist` (`mail.blacklist`) — meta
  (`_inherit = ['mail.thread']`, `_rec_name = 'email'`, `_unique_email` constraint), the 2
  fields (`tracking=1`/`tracking=2`), `create` (normalize + dedupe + `ANY(%s)` SQL lookup +
  union with existing), `write` (email normalization), `_search` (rewrite `email` conditions
  on the normalized address), `_add`, `_remove`, `mail_action_blacklist_remove`, `action_add`.
- `models/mail_alias_domain/call_artifact.rs`: `MailCallArtifact` (`mail.call.artifact`) —
  meta (2 `models.Constraint`), the 6 fields, `_constrains_artifacts_overlap`,
  `_get_artifacts_grouped_by_call`, `_is_overlap_candidate`, `_check_artifacts_overlap`,
  `_compute_media_id` (`search_fetch` + `grouped`), `_get_related_call`,
  `_is_recording_media`, `_is_recording_available`, `_send_recording_available_email`,
  `_unlink_cleanup_media_attachment` (`@api.ondelete(at_uninstall=False)`).
- `models/mail_alias_domain/canned_response.rs`: `MailCannedResponse`
  (`mail.canned.response`) — meta (`_order = 'id desc'`, `_rec_name = 'source'`), the 6
  fields (callable `domain` of `group_ids` as a `DomainSpec::Callable` closure),
  `_compute_is_shared`, `_compute_is_editable` (`_filtered_access` create/write),
  `create`/`write`/`unlink` calling `_broadcast`, `_broadcast`, `_store_canned_response_fields`.
- `models/mail_alias_domain/composer_mixin.rs`: `MailComposerMixin` (`mail.composer.mixin`) —
  meta (`_inherit = ['mail.render.mixin']`, abstract), the 7 fields, `_compute_subject`,
  `_compute_body`, `_compute_body_has_template_value` (the `html_sanitize` comparison of
  `email_outgoing`), `_compute_lang`, `_compute_is_mail_template_editor`,
  `_compute_can_edit_body`, `_render_lang`, `_render_field` (the full
  `bypass_restricted_rendering` / template-delegation logic).

## Not ported (todo!() in code)
- `MailCannedResponse._broadcast` — needs `odoo.addons.mail.tools.discuss.Store`
  (`Store.Stores`), the discuss tools are a unit that has not landed
  (mail_canned_response.py:76).
- `MailCannedResponse._store_canned_response_fields` — needs
  `mail.tools.discuss.Store.FieldList` for the same reason (mail_canned_response.py:89).
  `create`/`write`/`unlink` call `_broadcast`, so they panic at run time until the Store
  lands; the rest of their bodies (super call, ordering) is ported.

## Dropped (no Rust equivalent needed)
- `MailAliasMixin.alias_name` / `alias_defaults = fields.Char/Text(inherited=True)` —
  redeclarations of `_inherits`-provided fields; the port's registry copies the `mail.alias`
  fields down itself (`_add_inherited_fields`), so the redeclarations carry no information.
- `MailAliasMixin._check_inherits_access = False` — `ModelMeta` has no such attribute in the
  port; the check would always run like the Python default.
- `MailCannedResponse.group_ids`: `falsy_value_label=_lt("🔒 Private")` — a view-only label,
  `FieldDef` has no such parameter.

## Deviations from the Python behaviour
- `MailAliasDomain`: the dict of `_sanitize_configuration` travels by value through the
  dynamic call; the port relies on the method's return value (the Python version both
  mutates and returns it) — same observable behaviour for `create`/`write`.
- `MailAliasMixin.alias_id`: Python queues `_init_column_alias_id` as a post-init function
  through the field attribute `init_storage=lambda model: model.pool.post_init(...)`; the
  port's `FieldDef` cannot carry it. The method is ported and registered but never scheduled
  (see "For the integrator"). Its body also reads `_mail_get_companies()` through a dynamic
  call (the result travels as `{record id: company ids}` per contract §13).
- `MailCannedResponse.source`: Python `copy=mark_as_copy('source')` appends " (copy)" to the
  copied shortcut; `FieldDef.copy` is a bool, the port falls back on a plain copy
  (`.copy(true)`).
- `MailComposerMixin.body`: `render_engine='qweb'` has no `FieldDef` parameter and is not
  stored; `render_options={'post_process': True}` is stored as `.html_option("post_process",
  true)`.
- `BYPASS_RESTRICTED_RENDERING` (`mail_render_mixin.py:23`, a Python `object()` sentinel)
  travels through contexts as the marker string
  `__opr_bypass_restricted_rendering__` (`composer_mixin.rs`); the unit that ports
  `mail_render_mixin.py` must compare the context key against the same marker.
- `MailBlacklist._search`: the port maps the domain leaves through their legacy form
  (`Domain::iter_legacy` → rewrite the `email` leaves → `Domain::new`), because
  `DomainCondition`'s fields are crate-private; this is the same walk Python's
  `map_conditions` does, one leaf at a time.
- Recordset-keyed dicts (`_mail_get_companies`, `_alias_get_alias_domain_id`,
  `_get_artifacts_grouped_by_call`) are kept as ordered pairs (`Vec<(record, value)>` or
  `{'record': ids, ...}` items), since recordsets cannot be dict keys in a `Value`.

## Dependencies added
- none (only crates already listed in the unit crate / mail crate `Cargo.toml`:
  `regex` for `dot_atom_text`, `odoo-tools::mail` for `email_normalize`/`is_html_empty`/
  `html_sanitize`).

## For the integrator
- `MailAliasMixin.alias_id`: wire the Python `init_storage` attribute — at field setup,
  queue `model._init_column_alias_id` through `Registry::post_init` for every model
  extending `mail.alias.mixin` (mail_alias_mixin.py:21). Until then the method exists but is
  never scheduled.
- `MailCannedResponse._broadcast` / `_store_canned_response_fields`: replace the two
  `todo!()`s once the discuss `Store` (`odoo/addons/mail/tools/discuss`) is ported.
- `BYPASS_RESTRICTED_RENDERING`: `mail_render_mixin.py`'s unit must use the same marker
  constant when it checks `env.context.get("bypass_restricted_rendering") is not
  BYPASS_RESTRICTED_RENDERING`; ideally move the constant to the render-mixin unit and
  reference it from `composer_mixin.rs`.
- `DOT_ATOM_TEXT` (`alias_domain.rs`) is transcribed from unit mail-mdl-mail_activity_mixin's
  `mail_activity_mixin/alias.rs` (INTEGRATION comment in the file) — deduplicate to one
  definition once the crate compiles as a whole.
- `record_companies` (entry file) browses the `_mail_get_companies()` result of unit
  mail-mdl-mail_thread as `{record id: company ids}`; confirm that unit's serialization
  matches.
- `mail.call.artifact` depends at run time on `discuss.call.history` (fields
  `artifact_ids`, `channel_id`) and `mail.render.mixin` (`_render_encapsulate`, with
  `context_record` traveling as record ids) — all called dynamically, nothing to link, but
  the receiving units must accept those argument shapes.
