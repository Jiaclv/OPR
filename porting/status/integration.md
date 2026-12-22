# integration (cross-crate list of the lead)
- Crate: all
- Source: —
- Status: partial
## Ported
- This file: what the integrator has to connect between crates, collected from the
  "For the integrator" sections of the unit status files. An item leaves this list
  when it is done.
## Not ported (todo!() in code)
### odoo-orm (environments, unit orm-core)
- `Environment(cr, None, {})` — done 2026-12-22: `Environment::without_user(cr, context, registry)` (uid `NO_USER_ID = 0`); `env.transaction.default_env = env` — done: `Transaction::set_default_env(&env)`
- `FieldDef::compute_sql` — done 2026-12-22: `FieldDef::compute_sql(ComputeSqlSpec)` with `ComputeSqlSpec::Name("_compute_sql_x")` (a model method receiving the table alias through the calling convention and returning the SQL text, or `[sql, params]`) and `ComputeSqlSpec::Closure(fn(&Records, &TableSQL) -> BoxedFieldFuture<SQL>)`; used by `field_to_sql`, the many2one/binary `to_sql`, `field_has_sql` and the searchable/sortable/groupable descriptions. The addon units that parked their SQL producers in free functions (account_account `compute_sql_*`, account_move_2's alias→text methods) connect them at their crate integration
- `FieldDef::convert_to_onchange` has no Python counterpart any more — delete (orm-fields-1)
### odoo-tools (safe_eval, unit tools-c)
- A hook to inject host callables into an eval context (`ref`, `obj`, `Command` in `tools/convert.py` `_get_eval_context`); convert.rs currently passes marked values that fail as "not callable" (modules-convert)
### odoo-http ↔ odoo-service
- `impl odoo_http::router::RpcServices for odoo_service::model::ModelRpcServices` + `set_rpc_services(..)` at server start (service-rpc)
- `retrying(...)` around `execute_cr_call` (service-rpc → http-dispatch)
### odoo-modules
- `Manifest` methods ↔ the free functions of module.rs (mapping in modules-graph.md)
- `db.rs` todos that `all_addon_manifests` / `neutralize_database` (modules-graph) now provide
- `load_openerp_module` → the registry of addon crates `odoo_addons::all()` (modules-graph)
- `manifest_get_translations` → `get_po_paths` (modules-translate-io)
- `odoo.service.db` (the `db` RPC service: `exp_db_exist`, `exp_create_database`, ...) has no file in the port (service-rpc)
- commands go through `cli_command::parse_config` (cli-base); the command table is wired (all 14 commands resolve to their `run`)
- `server.rs` `WorkerHandle` / `WorkerClass` stand-ins ← the real `server_workers::{Worker, WorkerHTTP, WorkerCron}`; a hidden `--worker=<http|cron>` entry that rebuilds `PreforkServer` and calls `run()`; cross-process heartbeat IPC (service-server, service-workers)
### odoo-modules (loading, unit modules-loading)
- `load_data`'s `convert_file` ← `convert::convert_file` (modules-convert); the local mirrors `LoadMode`/`IdRef`/`ret_value`/`ret_records` go
- `LoadingState` (the loading bookkeeping Python keeps on `Registry`: `_reinit_modules`, `_force_upgrade_scripts`, `_database_translated_fields`, ...) → fields of `Registry` again once orm-registry makes them interior-mutable; `loading_environment` must share the registry being loaded
- `ModuleNode` needs public mutators (`node_mut`) and `ModuleGraph::_imported_modules` must be `pub` (modules-graph)
- hooks (`pre_init_hook`/`post_init_hook`/`uninstall_hook`) ← the addon registry (`odoo_addons::all()`)
- the test block (`odoo.tests.loader`, `wasSuccessful`) ← tests-core; `report` parameter is a placeholder
- `Registry::new` must call the loader hook from a blocking context (`block_in_place`, multi-thread runtime)
### odoo-orm (models_access, unit orm-access)
- replace the local `get_public_method` of service-rpc/model.rs by the port of `odoo.models.get_public_method`
### odoo-orm ↔ odoo-tests (unit tests-integration, 2026-12-22)
- `odoo_orm::test_support`: the flushing cursor's simulate-commit branch (state stack swap, `cr._closing`, the ormcache parent layer), a public `wrote` setter on the cursor, the Registry test-cursor mode (`registry_test_mode`)
- the `Cursor` query-recording hook (`assertQueries`) and the unaccent hook (crate `odoo` / odoo-orm)
- `get_view_refs` needs an lxml-node argument convention
### odoo-tests ↔ lower crates (unit tests-integration)
- odoo-modules: `_check_faketime_mode` must become `pub`
- odoo-service: a global handle on the running threaded server (`http_spawn`)
- odoo-http: router hooks for the profiler; a websocket client (`_open_websocket`) and an xml-rpc client (`Transport::request`) — two new crates
- design debt: the runner builds plain `TestCase`s; the per-entry `setUp` overrides of `BaseCase`/`TransactionCase`/`HttpCase` need a per-entry factory + hook mechanism (see tests-integration.md)
### odoo-service (unit cli-base / tools-g)
- `DuplicateEnv`/`DuplicateModel`/`DuplicateField` adapters over `Environment`/`ModelClass` for `odoo_tools::duplicate::duplicate_models` (cli_duplicate.rs; a benchmark data tool, low priority)
### account crate (cross-unit conventions, for account-integration)
- **`@contextmanager` methods**: every unit ported them as `*_impl` free functions taking the with-body as a closure (`account_move_4::sync_*`, `account_move_5::{_get_edi_creation, _disable_discount_precision}`, `account_move_7::tooling::{disable_recursion, conditional_add_to_compute}`, `account_move_7::hooks::send_only_when_ready`, `account_move_line_3::{_prepare_analytic_distribution_line, _conditional_add_to_compute}`); the registered bodies are `todo!()`. Within the integrated crate the callers use the `*_impl` functions directly (no dynamic call) — replace the `todo!()` call sites of `create`/`write`/`_sync_dynamic_lines`/`_reconcile_plan` with them.
- **callable parameters** that cannot travel in a `Value`: `_prepare_invoice_aggregated_taxes` (4 callables), `aggregate_base_lines_tax_details` (grouping function — agree a convention with the `account_tax_*` units), `message_new`'s `_partner_find_from_emails_single(filter_found=...)` (mail).
- **ORM slots that exist since 2026-12-22** (reconnect what the units dropped or parked): `FieldDef::compute_sql(..)` (account_account `compute_sql_*`, account_move_2 alias→text methods, account_payment_term `_compute_sql_currency_id`, the local `compute_sql_*` free functions), `ModelMeta::index(TableObject)` (the `CLASS_INDEXES` of account_move_2 / account_move_line and the two `models.Index` dropped in account_payment), `ModelMeta::explanation(..)` (account_payment), `FieldDef::group_expand(..)`, `ModelMeta::rec_names_search(..)`, `FieldDef::tracking(true)`, `ModelMeta::fold_name(..)`, `Records::_has_cycle`, `odoo_orm::record_snapshot::eval_with_records` (safe_eval over records), `OdooError::RedirectWarning`.
- **a `Query` travels as a token** (`Query::to_token` / `from_token`, since 2026-12-22): the search methods that Python ends with `return [('id', 'in', query)]` return the legacy leaf with the token as its value (`Domain::new_internal` reads it), and the registered `_search` overrides return `Ok(Ret::Value(query.to_token()))` — the two overrides of the units still in flight (`account_move_line_2` crud_read, `account_tax_2` name_search) still return the SQL text of the select: switch them to the token, and complete the `todo!()`s that mention "Query cannot travel through Ret" with it (`ir_attachment/access.rs` and `res_groups.rs` are switched). `'alias' in query._joins` is `Query::has_join` (never `join_kind(..)`, which errors on an unknown alias).
- **`search` dispatch** (done 2026-12-22 in the ORM): `search`/`search_fetch`/`search_count` call `search_query`, which goes through the method chain when the class has an `_search` that is not the base one (`Records::search_query`, models_search.rs) and takes the override's token back as the `Query`; an override that returns something else is an error ("did not return its query as a token").
- **translations**: Python's `odoo.tools.translate` was ported into `odoo-modules::translate_io` (`get_python_translations`, `TranslationImporter` — unit modules-translate-io), not into odoo-tools; no addon crate depends on `odoo-modules` yet. The account crate needs that dependency (workspace entry) or a re-export from odoo-tools before `chart_template::get_python_translation`, `chart_template_3::_load_translations` and the l10n units can complete (their `todo!()`s name the Python lines).
- **`account.tax` has no defining unit**: the plan's `account-mdl-account_tax` covers only the module head (account_tax.py L1-51) and the class declaration (L54-62: `_name`, `_inherit = ['mail.thread']`, `_description = "Tax"`, `_order = "sequence,id"`, `_check_company_auto`, `_rec_names_search`, `_check_company_domain`) lies in the extending unit `account_tax_2` — add the defining `ModelMeta::new("account.tax")` at the account integration (same check for the other models whose class line falls into an `_2` unit).
- **account.root has string ids** (the first two digits of the account codes: `browse("57")`, `root.id == "57"`, `_search` → `browse(sorted(ids))._as_query()` as `VALUES ('57'), ..`): the ORM's `Id` is `Db(i64) | New(_)` — this needs a string id variant (`Id::Code(String)` and the `Id` matches across the ORM and the addons: planned ORM work for a quiet window, no workers in flight), the 4 `todo!()`s of `account_report/root.rs` wait for it and `account_reports` builds every expression on it. `_table_sql = SQL('(0)')` and `_auto = False` are on the meta since 2026-12-22.
- **local transcriptions to point back to their owner**: `MAX_HASH_VERSION` / `LOGGER_NAME` / `type_reverse_map` → `account_move`; the two `sequence.mixin` regexes → the res_currency unit (`sequence_mixin.py`); `ACCOUNT_TYPE_SELECTION` → account_account; `TYPE_TAX_USE` → account_tax; the `get_lang`/`formatLang`/`format_date` helpers duplicated per unit → **`odoo_orm::lang`** (`get_lang(recs, lang_code)`, `format_lang`, `format_date`, `format_datetime`, `format_time`, `parse_date` — since 2026-12-22, they resolve the lang from the registry's `res.lang`, the precision from `decimal.precision`, the currency from its record; the units' local `get_lang` stand-ins and the `todo!()`s that mention `get_lang`/`formatLang` are replaced by them).
- **dropped `tracking=True`** on fields of the units written before the slot existed — belongs to the bulk reconnection at account-integration (`FieldDef::tracking(true)` exists since 2026-12-22; account_account and account_move_line already carry theirs); `odoo_tools::misc::get_lang` is itself a `todo!()` (needs res.lang).
- third-party / missing units: `account/tools/structured_reference.py` needs `python-stdnum` (unit account-tools-structured_reference, planned 2026-12-22); lxml HTML parser for `_set_links_to_new_tab`; `RedirectWarning` is `OdooError::RedirectWarning` since 2026-12-22; `clean_action` is a web unit; `current_test` lives in odoo-tests (`CurrentTest`); `odoo_tools::i18n::format_list`.
## Dropped (no Rust equivalent needed)
- (nothing here yet)
## Deviations from the Python behaviour
- (see the unit status files)
## Dependencies added
- (see the unit status files)
## For the integrator
- The per-unit lists: each `porting/status/<unit>.md`.
