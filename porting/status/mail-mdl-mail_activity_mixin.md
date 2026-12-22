# mail-mdl-mail_activity_mixin
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/mail_activity_mixin.rs`)
- Source: addons/mail/models/mail_activity_mixin.py, mail_activity_plan.py,
  mail_activity_plan_template.py, mail_activity_type.py, mail_alias.py
- Status: complete (no `todo!()`; `u.cmd mail-mdl-mail_activity_mixin test`
  green, zero warnings)

## Ported
- mail_activity_mixin.rs: entry module — the shared dynamic-call helpers
  (`db_id`, `ret_value`, `ret_records`, `ids_of_value`, `rec_ids_value`,
  `id_or_false`, `ids_value_list`, `domain_value`, `or_false`), the
  `MailActivityMixin` (`mail.activity.mixin`) abstract `ModelDef` with all 11
  fields (incl. `activity_ids` one2many with `bypass_search_access`,
  `activity_state` with `compute_sql`, the related/search fields and the
  `activity_plans_ids` many2many with an empty relation for the registry to
  compute) and all 29 methods registered with their decorators, `defs()` and
  the meta/fields/methods/domain tests.
- mail_activity_mixin/mixin.rs: every `MailActivityMixin` method body — the
  computes (`_compute_activity_plans_ids`, `_compute_activity_exception_type`,
  `_compute_activity_user_id`, `_compute_activity_state`,
  `_compute_activity_date_deadline`, `_compute_my_activity_date_deadline`),
  the field search methods (`_search_activity_plans_ids` with the
  boolean-query rewrite of mail_activity_mixin.py:108-132,
  `_search_activity_exception_decoration`, `_search_activity_date_deadline`,
  `_search_activity_user_id` with the boolean `partition`,
  `_search_activity_type_id`, `_search_activity_summary`,
  `_search_my_activity_date_deadline`), `_compute_sql_activity_state`
  (the `LEFT JOIN LATERAL` sub-select with `SIGN(EXTRACT(day ...))` and the
  CASE translation, built on `Records::_search` + `Query::subselect` +
  `TableSQL::from_token`), the `write` override (the trigger-tree root check +
  `add_to_compute` of `mail.activity.res_name`), the four
  `action_reschedule_my_next_*`, `activity_send_mail`, `activity_search`,
  `_activity_schedule_create_vals`, `activity_schedule`,
  `_activity_schedule_postprocess` hook, `_activity_schedule_with_view`,
  `activity_reschedule`, `activity_feedback`, `activity_unlink`.
- mail_activity_mixin/mail_activity_plan.rs: `MailActivityPlan`
  (`mail.activity.plan`) — meta (`_order = 'id DESC'`), all 8 fields (the
  dynamic `selection='_get_model_selection'`, the stored computed
  `res_model_id`) and all 5 methods + tests.
- mail_activity_mixin/mail_activity_plan_template.rs:
  `MailActivityPlanTemplate` (`mail.activity.plan.template`) — meta
  (`_rec_name = 'summary'`), all 15 fields (the `parent.res_model` domain
  expression of `activity_type_id`, the stored computes with defaults) and all
  10 methods incl. `_get_date_deadline` (the `relativedelta(**{delay_unit:
  delay_count})` through `odoo_tools::date_utils::RelativeDelta` + the
  temporal `add`/`subtract`) and `_determine_responsible` + tests.
- mail_activity_mixin/mail_activity_type.rs: `MailActivityType`
  (`mail.activity.type`) — meta, all 22 fields (the explicit
  `mail_activity_rel` many2many, the two display-only non-stored fields, the
  indexed `create_uid`) and all 11 methods (`write` with the master-type model
  guard, `_unlink_except_todo` `@api.ondelete(at_uninstall=False)`,
  `action_archive`, `unlink` retargeting activities to the To-Do type,
  `_get_date_deadline`, `_compute_delay_label` through
  `selection_description_selection`, `_get_model_info_by_xmlid`) + tests.
- mail_activity_mixin/alias.rs: `MailAlias` (`mail.alias`) — meta (the
  `_rec_names_search` and the `_name_domain_unique` UniqueIndex
  `(alias_name, COALESCE(alias_domain_id, 0))`), all 12 fields (the
  `btree_not_null` stored `alias_full_name`, the company default of
  `alias_domain_id`) and all 19 methods: the five constrains
  (`_check_alias_domain_id_mc` with the owner/target company-domain check
  through `_mail_get_company_field`, `_check_alias_is_ascii` with the
  rfc5322 `dot_atom_text` regex, `_check_alias_defaults` through
  `safe_eval::const_eval`, `_check_alias_domain_clash`), the computes
  (`_compute_alias_full_name`, `_compute_display_name`, `_compute_alias_status`),
  `create`/`write` with `_check_unique` (the Domain.OR unicity search and the
  two UserError messages), the model sanitizers (`_sanitize_allowed_domains`,
  `_sanitize_alias_name`, `_is_encodable`), the actions
  (`open_document`, `open_parent_document`) and the mail-gateway bodies
  (`_get_alias_bounced_body` with the author lang context switch,
  `_get_alias_bounced_body_fallback`, `_get_alias_contact_description`,
  `_get_alias_invalid_body`, `_alias_bounce_incoming_email`). The module-level
  `atext`/`dot_atom_text` regexes are `LazyLock<Regex>` constants.

## Not ported (todo!() in code)
- none — every symbol of the five Python files is ported.

## Dropped (no Rust equivalent needed)
- `import logging` / `_logger = logging.getLogger(__name__)` — replaced by
  `odoo::netsvc::Logger::new("odoo.addons.mail.models.mail_activity_mixin")`
  (see Deviations).
- `from markupsafe import Markup` — the Markup/str distinction is Python
  HTML-escaping machinery; the bounce bodies are plain strings
  (`odoo_tools::mail` documents the same drop).
- `from collections.abc import Iterable` — the "is a collection" check is a
  match on the `Value` variants (`Array`/`Tuple`), strings and bools excluded
  by construction.
- the `ast.literal_eval` import — `odoo_tools::safe_eval::const_eval` covers
  it (its doctest mirrors `literal_eval`).

## Deviations from the Python behaviour
- Search methods that Python ends with `return NotImplemented`
  (`_search_activity_*` on negative operators) raise
  `OdooError::internal("NotImplemented")`: the search machinery
  (`domains/condition.rs::_optimize_field_search_method`) handles a raised
  error exactly like Python's NotImplemented branch (domains.py:1071-1108 —
  try the inverse operator, then raise "Unsupported operator").
- `_determine_responsible` returns `{'responsible': <ids Value>, 'error': ...,
  'warning': ...}`: a recordset cannot travel inside a `Value` (contract §14),
  so the responsible is its id (or `False`), as the RPC layer does.
- `_determine_responsible`'s `applied_on_record.mapped(fname)`: the applied
  recordset travels through the dynamic call as ids (contract §13), so the
  port browses them on the plan's target model (`plan_id.res_model`, the only
  model plans are applied on); a caller passing another model lands in the
  Python `except`-branch warning ("We were not able to fetch value of field").
- `_activity_schedule_create_vals` resolves `activity_user_id_fname` through
  `Records::mapped_recs`: a non-relational path takes the same warning branch
  as Python (whose `mapped` returns a list that fails the `isinstance` check) —
  same outcome, different mechanism.
- `_compute_sql_activity_state`: Python's named SQL arguments
  (`SQL("CASE WHEN %(col)s ...", col=col)`) are spliced positionally
  (`SQL::format` has no SQL-valued named args); `table._make_alias(
  'activity_state')` is built with **no model bound**, matching Python's
  `_make_alias` default (`orm/query.py:348`) so the lateral column reads as a
  plain qualified identifier.
- `_sanitize_alias_name`: the lookahead regex
  `re.sub(r'^\.+|\.+$|\.+(?=\.)', '', s)` has no `regex`-crate equivalent; the
  port collapses interior dot runs to one dot (`\.{2,}` → `.`) and trims the
  ends — same result (verified case by case in the source comment).
- `_is_encodable` supports the charsets the mail gateway uses ('ascii',
  'utf-8'); any other charset raises an internal error where Python raises
  `LookupError` from `str.encode`.
- `_check_alias_domain_id_mc` drops the `with_prefetch` batching of the
  owner/target fetches (the port's `Records::with_prefetch` is a no-op) —
  same checks, more queries.
- `_check_unique` receives the alias domains as ids (contract §13) and browses
  them back; the per-domain name buckets are a `Vec<(Records, Vec<String>)>`
  with recordset equality instead of a Python dict.
- `_logger.warning(...)` goes through `odoo::netsvc::Logger::new(...)` because
  the `log` crate is **not** in the mail addon crate's dependency list (the
  same pattern as `base`'s `ir_mail_server.rs`).
- Related many2one fields without an explicit comodel (`company_id` of
  `mail.activity.plan.template`, `suggested_next_type_id`) declare their
  comodel explicitly (`res.company` / `mail.activity.type`): Python derives it
  from the `related` chain during setup, the port's `FieldDef::setup_attrs`
  has no such derivation.
- `activity_plans_ids` (many2many without relation/columns) is declared with
  empty relation strings — the registry setup computes them, as Python's
  `_setup_relational` naming rules do.
- Test fixtures use a bare null-cursor registry (the domain rewrites of the
  search methods need no database); no PostgreSQL-dependent test exists.

## Dependencies added
- none (uses `chrono`, `regex`, `odoo-tools`, `odoo-orm` already in the unit
  manifest; `indexmap` and `log` are deliberately avoided — see Deviations).

## For the integrator
- Optional: add `log = { workspace = true }` to `crates/addons/mail/Cargo.toml`
  and switch the four `_logger.warning` sites in
  `mail_activity_mixin/mixin.rs` to `log::warn!` — the current
  `odoo::netsvc::Logger` form compiles without the dependency.
- All cross-model access goes through dynamic `recs.model(..).call(..)`:
  `mail.activity` (`_default_activity_type_for_model`, `action_feedback`,
  `action_reschedule_today/tomorrow/nextweek/customdate`, `create`, `write`,
  `unlink`), `mail.template`, `mail.thread` (`message_post_with_source`,
  `_routing_create_bounce_email`, and every model's
  `_mail_get_company_field`), `ir.model.data` (`_xmlid_to_res_id`),
  `ir.model` (`_get`, `_get_id`), `ir.qweb` (`_render`), `res.partner`,
  `res.company`, `res.users`, `mail.alias.domain` (`bounce_alias`,
  `catchall_alias`, `company_ids`), and the same-unit
  `mail.activity.plan.template._check_activity_type_res_model`. No static
  dependency on another unit's module.
- `_determine_responsible`'s applied-record resolution assumes
  `plan_id.res_model` (see Deviations); if the integrator prefers, a richer
  recordset-encoding convention could restore Python's exact behaviour.
