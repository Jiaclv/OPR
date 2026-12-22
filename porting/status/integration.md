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
## Dropped (no Rust equivalent needed)
- (nothing here yet)
## Deviations from the Python behaviour
- (see the unit status files)
## Dependencies added
- (see the unit status files)
## For the integrator
- The per-unit lists: each `porting/status/<unit>.md`.
