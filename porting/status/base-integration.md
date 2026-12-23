# base-integration
- Crate: odoo_addon_base (the whole `crates/addons/base/**`)
- Source: every unit of `odoo/addons/base` (31 porting units + the wizard)
- Status: complete — the crate is one coherent compiling, tested unit; the
  remaining `todo!()`s are documented gaps with their owning crates.

## Integration pass (what was connected)
- Module tree: `lib.rs` gained `pub mod models;` (the crate's models are public
  API per ARCHITECTURE.md — `odoo_addon_base::models::...`; this also silenced
  the 8 `pub use` warnings of the unit entry files). The 31 unit modules were
  already wired in `models.rs` by the unit passes.
- ormcache (the lead's committed `OrmCache::of_method` API):
  - `ZeepOrmCache::add` (res_company.py:587) now writes back through
    `OrmCache::of_method(...).get_value(...)` + `add_value(...)` (async).
  - `_get_cached_web_translations_hash` (ir_http.py:610) reads
    `_get_web_translations_hash`'s cache with `OrmCache::get_value(.., v!(""))`.
  - `get_field_string` / `get_field_help` / `get_field_selection`
    (ir_model.py:1590-1648) dispatch `_get_fields_cached` through
    `Records::call` again (the ormcache'd method, `env.lang` key resolves).
  - `_visible_menu_ids` keeps its ormcache registration; the evaluator of the
    committed ORM resolves its `frozenset(self.env.user._get_group_ids())`
    key, so no change was needed.
- Query token: `_search_model_data_id` (ir_ui_view.py:319) returns the
  `[('id', 'in', token)]` triple via `Query::to_token`, like the lead's
  convention in odoo-orm.
- ir.actions.server: `_compute_webhook_sample_payload` reads the
  `WEBHOOK_SAMPLE_VALUES` table of the sibling unit file
  (`crate::models::ir_actions::{webhook_sample_value, webhook_sample_values}`).
- res.users / res.users.apikeys: the four `@check_identity` methods call the
  ported decorator (`crate::models::res_users::check_identity::check_identity`,
  `mod check_identity` made `pub`); the request helpers of
  `res_users/check_identity.rs` (`have_request`, `identity_check_last`,
  `request_ip`, `request_remote_addr`, `request_cookie_tz`,
  `request_best_lang`, `request_session_sid`, `session_set_session_token`) are
  wired to `odoo_http::root::request_opt()` / the `Session` API.
- res.users groups: `_has_group` / `_search_role` use
  `res.groups._get_group_definitions()` (dynamic call + `res_groups::
  set_definitions_from_value`) — `group_definitions_get_id` and
  `light_and_regular_group_ids` are implemented; `request_session_debug`
  reads `odoo_http`'s session; `tz_offset` uses `chrono-tz` (both crates were
  already in the crate manifest).
- res_users_2: the `_assert_can_auth` call sites keep documented `todo!()`s —
  `Registry` (odoo-orm) still has no `_login_failures` bookkeeping (lower-crate
  gap), now named precisely in the messages.
- ir.attachment: the hand-rolled `Sha1` / `uuid4` / `uuid4_hex16` stand-ins are
  replaced by the `sha1` / `uuid` crates (`sha1_hex` keeps its signature);
  `_upload_file` imports `sha1::Digest`.
- res_users crypt_context: SHA-256/512, HMAC-SHA256/512, PBKDF2-HMAC-SHA512
  and the salts come from the `sha2` / `hmac` / `pbkdf2` / `rand` crates
  (passlib's `ab64` pair stays hand-written); every hashlib/hmac/passlib test
  vector still passes.
- ir.ui.view: the two `uuid.uuid4()` todos (create L637, copy_data L700) are
  wired with the `uuid` crate.
- odoo-orm `_has_cycle`: `ir.ui.view.has_cycle` and `res.partner
  ._check_parent_id` call `odoo_orm::models_misc::has_cycle`.
- `Environment::without_user` / `Transaction::set_default_env`: `_auth_method_none`
  and the expired-session branch of `_authenticate_explicit` use them (the
  Python `Environment(cr, None, ctx)` and `transaction.default_env = env`).

## The ir.qweb compile pipeline (the CompileContext unification)
- ONE `CompileContext`: the definition of `ir_qweb_2.rs` is canonical; it
  gained the `template` field. `ir_qweb/compiler.rs` re-exports it
  (`CompileContext`, `FunctionMap`, `NameGen`, `NsMap`) instead of its own
  struct; `engine.rs` / `pyexpr.rs` build it with `CompileContext::new(...)`
  and `options = env.context` (Python's `compile_context = self.env.context.copy()`).
- `_generate_code` calls `ir_qweb_2::compile_root(recs, &element, &mut ctx)`
  (ir_qweb.py:1186) — the compile pipeline is connected end to end.
- The eight seams at the bottom of `ir_qweb_2/compile.rs` call the part-1
  functions of `ir_qweb::{compiler, pyexpr}` (`_is_static_node`,
  `_append_text`, `_rstrip_text`, `_flush_text`, `_compile_expr`,
  `_compile_format`, `_compile_bool`); `_pre_processing_att` operates on the
  element directly (`compiler::_pre_processing_att(el)`), like Python's
  in-place `el.attrib` mutation.
- `element_nsmap` stays a `todo!()`: `odoo_tools::xml_utils` does not expose
  the sxd namespace declarations (lower-crate gap); the namespace-free
  branches of the pipeline are unaffected.

## The ir.ui.view postprocess/validation wiring (NameManager)
- The `NameManager` of base-ir-ui-view-base is now threaded through the whole
  traversal: view-2's `NodeInfo` carries the `name_manager` key (Python's
  `node_info['name_manager']`), and `_postprocess_view` /
  `_validate_view` are restored from the Python source with their stack loops
  (ir_ui_view.py:1460-1554 / 1846-1920), returning the NameManager.
- Every `todo!` marked "uses NameManager..." is replaced: `_add_missing_fields`
  (the virtual field nodes with `__groups_key__` / `data-used-by`),
  `_postprocess_attributes`, `_validate_attributes`, `_validate_expression`,
  `_validate_domain_identifiers`, and the tag helpers (calendar, field,
  filter, button, groupby, label, searchpanel...) call
  `has_field` / `must_have_fields` / `must_have_name` / `must_exist_action` /
  `must_exist_group` / `has_action` / `field_info` over the shared manager.
- `res.groups._get_group_definitions()` crosses as the data dict and is
  rebuilt with `res_groups::set_definitions_from_value` (the unit contract of
  base-access); `NodeRef` snapshots travel to the NameManager methods.
- `_get_x2many_missing_view_archs` and `_postprocess_tag_kanban` fetch the
  missing archs (`default_view` + `get_combined_arch_string`, parsed to
  trees) and append them to the field/kanban node.
- `postprocess_and_fields_xml` (ir_ui_view.py:1322) is implemented over
  `_postprocess_view` (the `(arch, models)` return, `models` from the
  NameManager tree). `postprocess_access_rights_xml` (ir_ui_view.py:1348)
  gained the group-filtering half (`from_key(...).matches(user_group_ids)`,
  tail handling, `<t>` unwrapping) over the shared group definitions.
- NameManager: added `add_available_name` and a `Debug` impl (small, used by
  the traversal).
- Known boundary gap: a registered method cannot hold the non-Send `XmlNode`
  across its awaits (the `method!` contract returns `+ Send` futures), so the
  `_check_xml` field validation and the `_compute_warning_info` postprocessing
  stop at their documented comments — the free functions are wired; running
  them inside the methods needs a public odoo-orm `block_on` bridge (the
  private `registry.rs::block_on_registry` is the pattern).

## New ORM slots (the lead's commit) landed in the units
- `_has_cycle`: `ir.ui.view` + `res.partner` (see above).
- `_search` returning a token: `_search_model_data_id` (see above).
- The `_compute_sql` slots (`ComputeSqlSpec`) exist in odoo-orm but have no
  consumer and `SQL` has no token to cross `Ret`: the two producer hooks
  (`res.partner._compute_sql_has_vat`,
  `properties_base_definition_mixin._compute_sql_properties_base_definition_id`)
  keep precise `todo!()`s; `has_vat` already declares
  `.compute_sql("_compute_sql_has_vat")`.
- `tracking` / `group_expand` / `rec_names_search` / `explanation` /
  `fold_name` / `index`: no `todo!` in the base crate was waiting on them
  (grep); the units that need them may now declare them.

## Not ported (todo!() still in code — 234 markers)
- The complete list lives in the code; the big families:
  - safe_eval eval-context recordset/callable gap (contract §13):
    `ir.actions.server` `run`/`_get_eval_context`/`_run_*`,
    `ir.actions.todo.action_launch`, the report-expression `object`.
  - The lxml/`Response`/`Stream` HTTP boundary: `ir.http` `_dispatch`/
    `_post_dispatch`/`_handle_error`/`_redirect`/`_serve_fallback`/`routing_map`
    /`_match`/`_get_converters`/`_generate_routing_rules`, `_geoip_resolve`,
    `ir.attachment._to_http_stream`, `keep_query`, the
    `ir.ui.view._check_xml` / `_compute_warning_info` tree walks (Send).
  - odoo-modules: `TranslationImporter` / `get_po_paths` /
    `get_datafile_translation_path` / `trans_export` / `get_iso_codes` /
    `StoredTranslations` / `modules.loading.*` / `Manifest.for_addon`.
  - odoo-tools: `code_translations.get_web_translations`. (Landed since:
    generator expressions in safe_eval (`Expr::GeneratorExp`, the bare
    `f(x for x in y)` argument and `(x for x in y)`, evaluated as a list —
    the two QWeb `test_compile_expr` cases run);
    `view_validation.get_dict_asts` — the `group_by` check of
    `_validate_attributes` runs; `speedscope::shorten` is `pub` and wired into
    `_compute_query_preview`; `math.floor/ceil` in odoo-tools as the `floor` /
    `ceil` QWeb values.)
  - odoo-orm gaps: `Registry._login_failures` (`_assert_can_auth`), the
    `compute_sql` consumer + `SQL` token, `Registry.loaded_xmlids` mutation
    (`ir.model.data.update_loaded_xmlids`), `Field.
    get_company_dependent_fallback`, `Field._insert_cache`, the
    `models.Index`/`_transient_max_hours`/`_table_sql`/`_allow_sudo_commands`
    meta slots.
  - PostgreSQL-only paths: `ir.cron._acquire_one_job` (SKIP LOCKED),
    `method_direct_trigger` log capture.
  - Third-party without a Rust port: `lettre` SMTP sessions, `zeep` SOAP,
    `lxml` (docutils RST rendering), python-slugify (documented deviation),
    JS minifier (`rjsmin`), babel timedelta formatting, `locale`/`zoneinfo`
    (res_lang format lookup — `zoneinfo` wired via chrono-tz).
- `ir.module.module.all_dependencies` stays `todo!()`: it needs
  `Records.web_search_read` of the web addon — a different crate (web-base-1).

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status files)

## Deviations from the Python behaviour
- `ZeepOrmCache::add` stores an updated copy through `add_value` (Python
  mutates the cached dict in place; `Value` maps are cloned on read).
- `_add_missing_fields` does not append the falsy `missing_groups` marker
  into `available_fields[name]['groups']` (Python appends `False`; the port's
  `Union` list cannot hold it).
- The validation/postprocessing fixtures assert the traversal boundary
  (`res.groups` absent from the fixture registry, no NameManager in
  `node_info`) instead of the removed `todo!` panics.
- The unicode-punctuation repair pass replaced the curly quotes/em-dashes the
  unit files carried inside Python message strings with ASCII (`\"` escapes or
  `-`); the messages match Python's wording, quoting is straight.
- `rjsmin`, python-slugify, werkzeug redirect details — see the unit files.

## Dependencies added
- none this pass (sha1/sha2/hmac/pbkdf2/rand/chrono-tz/glob/uuid/odoo-http/
  base64/log were already in `crates/addons/base/Cargo.toml`; all used now)

## For the integrator / the lead
- odoo-orm (lower crate, do NOT let addon units edit): a public `block_on`
  bridge (like the private `registry.rs::block_on_registry`) would let
  registered methods run the non-Send XML walks (`_check_xml` field
  validation, `_compute_warning_info`, `postprocess_and_fields`' registered
  form); `Registry._login_failures` for `_assert_can_auth`; a `compute_sql`
  consumer + an `SQL` token; `Registry.loaded_xmlids` mutation;
  `Field.get_company_dependent_fallback`; `Field._insert_cache`.
- odoo-tools: nothing open from this list any more (done: generator
  expressions in safe_eval; `view_validation.get_dict_asts`;
  `speedscope::shorten` is `pub`; the QWeb values `floor` / `ceil` are the
  `math.floor` / `math.ceil` builtins).
- odoo-http: the response hook (docs/HTTP_DESIGN.md §4) for the
  `_dispatch`/`_serve_fallback`/`_redirect` family.
- odoo-modules: the translation stack (see the families above).
- The scratch unit crates (`porting/tmp/units/*`) are stale now — regenerate
  them only if a unit resumes work.
