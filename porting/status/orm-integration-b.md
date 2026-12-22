# orm-integration-b
- Crate: odoo-orm (integration pass B — the write/create/read/search-side files)
- Source: odoo/orm/models.py (via the port files below)
- Status: partial — every todo whose waiter has landed is wired; the rest are
  documented gaps (base addons, odoo-modules, query.rs accessors)
## Ported
Call sites wired (file → what is now called):
- models_write.rs:767 `check_access` → `recs.call("check_access", …)` (unit
  orm-access; through the chain, like Python's dynamic call — addon overrides
  are honored)
- models_write.rs:774 `check_field_access` → `recs.call("check_field_access", …)`
  (unit orm-read; the field travels by name, contract §13)
- models_write.rs:781 `is_modifying_relations` → `Registry::is_modifying_relation`
  (registry_setup.rs, unit orm-registry; the stub now takes `&Arc<Registry>`)
- models_write.rs:788 `field_computed_of` → `Registry::field_computed()` +
  key→FieldDef resolution (unit orm-registry)
- models_write.rs:795 `cache_missing_ids` → `Cache::get_missing_ids` (base
  `Field._cache_missing_ids`, fields.py:1745), translated fields routed to
  `fields_textual::base_string_cache_missing_ids` (fields_textual.py:254)
- models_write.rs:815 / models_create.rs:1447 closure `determine_inverse` → the
  closure called with the recordset (fields.py:67 `determine`, the same shape as
  `_compute_field_value`)
- models_write.rs:830 `clear_cache_on_fields` →
  `models_cached::cached_spec` + `CachedSpec::clear_cache_on_fields`
  (models_cached.py:21/31; an empty `_clear_cache_on_fields` never invalidates)
- models_write.rs:837 `clear_cache_name` → `cached_spec` → `'stable'` (used by
  unlink models.py:3799 and create models.py:4227)
- models_write.rs:850 `check_company` → `Records::check_company` (unit orm-search,
  models_company.rs)
- models_write.rs:857 `search_records` → `recs.call("search", …)` (unit orm-search)
- models_create.rs:1290 `existing_module_names` →
  `env["ir.module.module"].sudo().call("search", …).mapped("name")`
  (models.py:4703)
- models_create.rs:1395 `Properties.create` → the base `Field.create`
  (fields.py:1665) writing each value through `fields_properties::write`
  (Properties has no `create` override in Python either)
- models_create.rs:1416 `add_missing_default_values` →
  `Records::_add_missing_default_values` (unit orm-read)
- models_create.rs:1455 `field_inverses_of` → `Registry::field_inverses()`
  (unit orm-registry)
- models_copy.rs:217 `filtered_access_read` → `Records::filtered_access("read")`
  (unit orm-access)
- models_copy.rs:237 `translated_copy_value` →
  `Records::_get_stored_translations` (unit orm-read) wired; the
  normalize/translated tail stays a todo (odoo-modules)
- models_schema.rs:386 `_add_sql_constraints` → the table objects of the model
  composition (`Registry::models_meta()[name].table_objects`, unit orm-registry)
  applied with `TableObject::apply_to_database`
- models_schema.rs:518 `table_object` → the same composition lookup (now takes
  the `Records`, the composition lives on the registry)
- models_read.rs:163 `fetch` fully wired → `_search([('id','in',ids)],
  active_test=False)` / `check_access` with the MissingError `exists()` fallback
  / `browse(ids)._as_query(false)` / `_fetch_query` per query / the forbidden
  tail (`difference().exists()`, `has_access`, sudo refetch,
  `invalidate_recordset`, `access_domain`, `make_access_error_message`). The
  `env._add_to_access_cache(fetched)` warm-up is skipped (no such method in the
  port — same documented deviation as `_search`; see Deviations)
- models_read.rs:346 `_fetch_query` Binary/Image arm →
  `fields_binary::read` (fields_binary.py:162, unit orm-fields-2)
- models_read.rs:529 `binary_convert` checksum → sha1 of the content
  (`Attachment._compute_checksum`, ir_attachment.py:470)
- models_read.rs:252 `_determine_fields_to_fetch` — already landed, now reachable
- models_defaults.rs:121/130 the relational command defaults access checks →
  `corecord.check_access("write"/"unlink")` +
  `corecord.check_field_access(field, "write")` (models.py:1393-1399)
- models_defaults.rs:272 `evaluate_default` `MethodSpec::Closure` arm → the
  closure called with the recordset (models.py:1354, `determine`)
- models_fields_access.rs:96/488 the `groups` Closure/Default arms → the closure
  called with the recordset / the `DefaultFn` with the recordset (same
  convention as the Name arm; resolves to the csv form)
- models_fields_access.rs:264 `aggregator` description → the base
  `_description_aggregator` probe (fields.py:1071): the shortcut, the inherited
  field, the `_read_group_select is BaseModel._read_group_select` check by
  comparing the chain head against the registered base fn, then
  `_as_query(false)` + `_read_group_select(table, "name:aggregator")`
- models_fields_access.rs:367 `groupable` description → the base
  `_description_groupable` probe (fields.py:1050): shortcut, inherited field,
  the `_read_group_groupby is BaseModel` check, then
  `Query(model).table` + `_read_group_groupby(table, name[:month])`
- models_search.rs:108 `search_fetch` now takes `Option<&[&str]>` (Python's
  `field_names=None`) and is fully wired → `_determine_fields_to_fetch` +
  `_fetch_query` + the non-stored forced computations (models.py:1485-1495);
  `search` passes `None` (so it prefetches the prefetchable fields, like
  Python), `name_search` passes `display_name`, `search_read` the requested
  fields, the registered form an optional list
- models_read_group.rs:568 property groupby →
  `fields_properties::property_to_sql` (fields.py `table[fname][property]`); the
  granularity step stays a todo (see Not ported)
- models_search/field_sql.rs:204 `property_to_sql` Properties branch →
  `fields_properties::property_to_sql` (which calls the landed
  `get_property_definition` through the chain); `generic_property_to_sql` made
  `pub(crate)` so fields_properties.rs can use it for its date/datetime branch
- models_fields_access.rs:288/244 helpers `description_groupable` /
  `description_aggregator` (async recursion boxed)
- Tests rewritten where they pinned the old todo messages: models_write.rs
  (a `check_access`-denying chain override, `test_write_runs_check_access`,
  `test_write_unknown_field_checks_access_first`, `test_unlink_needs_check_access`),
  models_create.rs (same deny fixture, `test_create_*`, the
  `_prepare_create_values` tests now complete with an `ir.default` stub returning
  no defaults, `test_add_precomputed_values_same_compute_group`),
  models_schema.rs (`test_get_property_definition_refuses_plain_field`,
  `test_add_sql_constraints_without_table_objects`,
  `test_sql_error_to_message_generic_fallback` with an `ir.model._get` stub),
  models_read.rs (the fetch tests complete on the cached fixture: 
  `test_read_fetches_through_the_query_builder`,
  `test_fetch_field_prefetches_the_group`, `test_fetch_field_without_prefetch`,
  `test_fetch_field_without_prefetch_context`,
  `test_get_metadata_log_access_reads_columns` — the fixture now caches the
  log-access columns, `secret` and the res.users `name`; new
  `test_binary_convert_web_format` pinning the sha1 checksum and
  `test_fields_get_non_stored_groupable` in models_fields_access.rs)
- Removed: models_write.rs `test_write_sorts_fields_by_update_order` (it only
  pinned a todo message; the ordering key is covered by
  `test_write_sequence`)
- Dependencies added (crates/core/odoo-orm/Cargo.toml): `sha1 = { workspace =
  true }` and `hex = { workspace = true }` (both were already in
  `[workspace.dependencies]`) — for the binary `checksum` of `_read_format`.
## Not ported (todo!() in code)
- models_write.rs:126 unlink ondelete — a `@api.ondelete` method's defining
  module (`func.__module__.split('.')[2]`, models.py:3678) is not carried by the
  port's `Method`; model_classes/method bookkeeping (unit orm-registry) would
  have to provide it
- models_write.rs:877 `_check_company_auto` (models.py:3991/4234, the
  `BaseModel` class attribute of models.py:493) — not carried by `ModelMeta`
  (model_class.rs, unit orm-core); every write/create end currently panics on it
- models_create.rs:1376 `_create` company-dependent INSERT values — base
  `convert_to_column_insert` (fields.py:1143) needs
  `ir.default._get_model_defaults` + `env.company` (base addon ir.default)
- models_copy.rs:250 `copy_data` translated fields —
  `StoredTranslations.normalize/translated` (odoo-modules translate.rs, unit
  modules-translate); `_get_stored_translations` is wired before it
- models_fields_access.rs:590 `sortable` description probe (fields.py:1033) —
  `_order_field_to_sql` is landed but still panics on the
  `Query._order_groupby` bookkeeping (models_search.rs:82); the try/except of
  the probe cannot run until the accessors exist
- models_read_group.rs:516 `sum_currency` — `res.currency._current_rate_sql`
  (base addon; returns an SQL object that cannot travel through `call`)
- models_read_group.rs:584 property groupby *granularity* — needs
  `SQLWithProperty` to be returned by `fields_properties::property_to_sql`
  (fields_properties.py:772 — unit orm-fields-2 file, integration worker A)
- models_read_group.rs:802 `day_of_week` orderby — `get_lang(env).week_start`
  (base addon res.lang)
- models_read_group.rs:1231 `_read_group_expand_full` registered form — the
  `groups` recordset cannot travel through `call` (contract §13)
- models_search.rs:82 `push_order_groupby` — `Query._order_groupby` has no
  public accessors yet (query.rs, unit orm-domain — worker A)
- models_search/field_sql.rs:135 company-dependent `to_sql` —
  `ir.default._search` + `get_company_dependent_fallback` (base addon)
- models_search/field_sql.rs:251 `week` granularity — `get_lang` (base addon)
- models_translations.rs:181/199/216/270 — `StoredTranslations`
  (odoo-modules translate.rs, unit modules-translate); see the proposal below
## Dropped (no Rust equivalent needed)
- `fetch`/`search_fetch` `env._add_to_access_cache(fetched)` — the read-access
  cache warm-up of environments.py; the port keeps no such env method (the same
  skip `_search` documents): skipping it only misses the cache, never a
  permission
## Deviations from the Python behaviour
- `check_access`/`check_field_access` (and the wired call sites) go through the
  method chain (`recs.call`), so addon overrides are honored like Python's
  dynamic attribute lookup; `Records::check_access` (inherent) remains the
  canonical body the registered method wraps
- the description probes catch `AccessError | Internal` where Python catches
  `(ValueError, AccessError)` — the port raises `Internal` where Python raises
  `ValueError` (invalid field expressions / groupby specs), so both mean "not
  sortable/groupable/aggregable"
- `getattr(env[comodel], '_access_domain_heavy', False)` of the probes: the
  class attribute is not carried by `ModelMeta`, the default (`False`) applies —
  comodels declaring `_access_domain_heavy` (ir.attachment, mail_message, …)
  are not excluded from the probes yet
- `search_fetch`/`search` now prefetch the prefetchable fields like Python
  (`search` passes `field_names=None`); before this pass the port passed an
  empty list and fetched nothing
- `_clear_cache_name`/`_clear_cache_on_fields` resolve through
  `models_cached::cached_spec` — a *plain* model (not CachedModel-derived)
  cannot declare them until `ModelMeta` carries the attributes
## Dependencies added
- sha1, hex (crates/core/odoo-orm/Cargo.toml, both from
  `[workspace.dependencies]`) — the binary checksum of `_read_format`
## Proposal: StoredTranslations (odoo-modules) — for the integrator
`models_translations.rs` (`_update_field_translations`,
`get_field_translations`) and `models_copy.rs` (`copy_data`) need the
`StoredTranslations` type of `odoo/tools/translate.py` (ported in odoo-modules
translate.rs). odoo-orm cannot depend on odoo-modules (it would be a cycle:
odoo-modules depends on odoo-orm). Options:
1. move `StoredTranslations`/`ParsedTranslation` into odoo-tools (it is a
   `tools/` type in Python — `odoo.tools.translate`), and have odoo-modules
   re-export it; odoo-orm then uses `odoo_tools::translate`. This is the
   faithful layout (Python: models.py imports from odoo.tools).
2. a callback registration: odoo-modules registers the
   normalize/translated/validate/fallback_langs closures with odoo-orm at load
   time (an inversion hook); models_translations calls the registered hooks.
   This keeps the type in odoo-modules but adds a mutable global.
Option 1 is the recommendation: the type is a plain data type over a dict of
lang→string plus the ParsedTranslation parser, no ORM machinery involved.
Until one of them lands, the four `todo!()`s of models_translations.rs and the
`copy_data` todo stay.
## For the integrator
- worker A (query.rs): add `push_order_groupby` / `order_groupby` /
  `clear_order_groupby` accessors on `Query`/`QueryState`, then replace the
  `push_order_groupby` helper at models_search.rs:76-83 (call sites
  `_order_field_to_sql`, and the m2o/order-groupby block of
  models_read_group.rs `_read_group_orderby`); after that, wire the sortable
  probe at models_fields_access.rs:590 (it can then call
  `model._order_field_to_sql(query.table(), name, SQL(), SQL())` inside
  try/except) and add `ModelMeta::check_company_auto` +
  `_rec_names_search`/`_access_domain_heavy` (model_class.rs) to replace
  models_write.rs:877 and the probe deviations
- worker A (fields_properties.rs): the date/datetime branch of
  `property_to_sql` (fields_properties.py:772/783) should build the port's
  `SQLWithProperty` with `crate::models_search::field_sql::generic_property_to_sql`
  (now `pub(crate)`); the property-groupby granularity todo of
  models_read_group.rs:584 resolves once `property_to_sql` can return it
- worker A: `fields_relational.rs` `One2many.read` (fields_relational.py:1020)
  can now call `Records::search_fetch`, whose `field_names` parameter is
  `Option<&[&str]>` (None = the prefetchable fields)
- worker C (models_recordset.rs): `field_get`'s `_fetch_field` call closes with
  the landed `Records::_fetch_field`; `field_set`'s `write` with the landed
  `Records::write` — the `should_panic` tests of models_company.rs /
  models_translations.rs / models_create.rs that pin those todos belong to them
- worker C (environments/cache.rs:601): the `MutexGuard` held across the
  `field_cache_key` await makes every registered method non-Send (the Send
  errors rooted in `method.rs:417` name my files' `crate::method!` blocks only
  as macro invocation sites)
- verification needs the whole crate to compile: A/C were still mid-edit at the
  time of writing (fields_relational.rs, table_objects.rs, models_recordset.rs,
  models_import_export.rs, domains/domain.rs async-to_sql recursion, cache.rs
  Send errors)
