# base-ir-actions-server
- Crate: odoo_addon_base (`crates/addons/base/src/models/ir_actions_server.rs` + `ir_actions_server/` submodule directory)
- Source: `odoo/addons/base/models/ir_actions.py` L546-1398 (`IrActionsServer`)
- Status: partial — every method of the Python class is ported; the paths that must carry recordsets/callables through a `Value` (evaluation contexts) are `todo!()`, like the sibling unit's `_get_eval_context`

## Ported
- `ir_actions_server.rs`: the `IrActionsServer` definition class — `ModelMeta` (`_name`, `_inherit=['ir.actions.actions']`, `_description`, `_table='ir_act_server'`, `_order='sequence,name,id'`, `_allow_sudo_commands=false`) and all 34 fields of L584-693, plus the module doc-map and `_logger`
- `ir_actions_server/compute.rs`: `_default_update_path`, `_warning_depends`, `_get_warning_messages`, `_compute_allowed_states`, `_compute_warning`, `_get_children_domain`, `_generate_action_name`, `_name_depends`, `_compute_name`, `_onchange_name`, `_compute_show_code_history`, `_compute_value_field_to_show` (incl. the inner `_get_value_field_to_show`)
- `ir_actions_server/relations.rs`: `_get_children_domain`, `_compute_available_model_ids`, `_compute_crud_relations`, `_traverse_path`, `_compute_webhook_sample_payload`, and the private typed `get_relation_chain` / `field_description_string` helpers
- `ir_actions_server/run.rs`: `run`, `_run`, `_can_execute_action_on_records`, `_run_action_code_multi`, `_run_action_multi`, `_run_action_object_write` (incl. the update_path traversal and the properties/command branch), `_run_action_webhook` (payload + postcommit/postrollback hooks), `_run_action_object_copy`, `_run_action_object_create`, `_get_eval_context`, `_eval_value`, private `get_runner`
- `ir_actions_server/actions.rs`: `create` (parent model/groups inheritance + history entries), `write` (history entry), `_check_python_code`, `_check_children`, `_get_readable_fields`, `create_action`, `unlink_action`, `history_wizard_action`, `_selection_target_model`, `_set_crud_model_id`, `_set_resource_ref`, `_set_selection_value`, `_set_property_selection`, `action_open_parent_action`, `action_open_scheduled_action`
- 10 `#[test]`s over a no-DB fixture (composed `ir.actions.server` class + stub `ir.model` / `ir.model.fields` / `ir.model.fields.selection` / `res.partner` / `ir.default`): `_eval_value` conversions (value/float/boolean/m2m add+set+clear/m2o incl. 0→False and non-numeric suppression/html + the `int()` ValueError), `_get_runner` mapping, `_run` warning raise + no-runner fallback, `_generate_action_name` (all four branches), `_compute_allowed_states`, `_default_update_path` (empty / first sensible / all-readonly), `_get_children_domain` legacy form, the two depends lists

## Not ported (todo!() in code)
- `_get_eval_context` — ir_actions.py:1158: the entries `'env'/'model'/'record'/'records'` are recordsets and `'UserError'/'log'/'_logger'` are callables; none can travel inside a `Value` (contract §13). The body builds everything it can (super's context via `call_super`, model_name, `record`/`records` from `active_model`/`active_id`/`active_ids`) before the todo. The super implementation itself (unit base-ir-actions, ir_actions.py:127) ends in the same kind of todo.
- `run` — ir_actions.py:1199: reads `'record'/'records'/'model'` back out of the evaluation context; unreachable until the eval-context gap is closed (it calls the real `_get_eval_context` first).
- `_run` — ir_actions.py:1226 (`eval_context['env'].context`), :1231 (`onchange_self` recordset from the context), :1238 (per-active_id rebind of `eval_context['env'/'records'/'record']` + runner call): same root cause. The warning check (raises the UserError the `ServerActionWithWarningsError` subclass wraps) and the no-runner warning log are live code.
- `_run_action_multi` — ir_actions.py:1023 (`eval_context['env']`): the no-eval-context branch (`self.env`) is fully ported.
- `_run_action_object_write` — ir_actions.py:1034 (`onchange_self` recordset stored in the context): the update_path branch (relation traversal, properties export merge, x2m Command handling, `write`) is fully ported.
- `_run_action_webhook` — ir_actions.py:1096: `requests.post(url, data=json_values, headers=..., timeout=1)` + `raise_for_status` + the ReadTimeout/RequestException log lines — no HTTP client dependency in the crate. The payload build (`json.dumps(vals, sort_keys=True, default=str)`) and the postcommit/postrollback hook registration are ported.
- `_compute_webhook_sample_payload` — ir_actions.py:958: `WEBHOOK_SAMPLE_VALUES` lives in ir_actions.py:521 (unit base-ir-actions, which exposes `webhook_sample_value`); the sample-value lookup is the todo. Everything else (payload build, sample-record `read`, `stringify_keys`, sort_keys + dumps) is ported.

## Dropped (no Rust equivalent needed)
- `_get_runner` as a registered method — Python returns a *method object*; the port keeps it as the private typed helper `run::get_runner` (returns the `MethodChain` + multi flag), not RPC-callable.
- `_get_relation_chain` as a registered method — Python returns a list of `Field` objects; the port keeps it as the private typed helper `relations::get_relation_chain` (`Vec<FieldDef>`, joined strings, property definition).
- `LoggerProxy` (ir_actions.py:29-51) belongs to unit base-ir-actions' line range; the evaluation-context `'_logger'` entry it would serve is behind the `_get_eval_context` todo.
- `ServerActionWithWarningsError` (ir_actions.py:541-543) — unit base-ir-actions' symbol; the port has one error type (see Deviations).
- The DB-backed cases of `addons/base/tests/test_ir_actions.py` (end-to-end `run()` tests, webhook mock test, path-traversal tests…) need PostgreSQL and are not ported; their no-DB expectations (float conversion, command shapes, name generation, sample-value table) are covered by the unit tests.

## Deviations from the Python behaviour
- `@api.depends(lambda self: self._warning_depends())` and `_name_depends()` are registered as their static lists (the port has no callable depends); `_warning_depends()`/`_name_depends()` themselves are ported and return the same lists.
- `_run` raises `OdooError::user("Server action … has one or more warnings…")` — the Python exception is its `UserError` subclass; for a single source of truth the integrator may switch the call to `models::ir_actions::server_action_with_warnings_error`.
- `_eval_value`'s result is keyed by the stringified record ids (a `Value::Object` cannot key by records); `_run_action_object_write` looks its action up with the same keying.
- `_traverse_path` returns `(model id, field id, property definition)` — the Python records cannot cross `Ret` (contract §13); `_compute_crud_relations` consumes it dynamically.
- `_get_children_domain` builds the same three conditions but with plain-string values where Python uses `unquote()` names (the port's `CondValue` has no unquoted variant — only the quotes of the repr differ); the `child_ids` field carries the exact string `str(self._get_children_domain())` produces: `[('&', '&', ('model_id', '=', model_id), ('parent_id', '=', False), ('id', '!=', id))]`.
- `_get_readable_fields` returns an ordered list (base order kept, extras appended) where Python returns a set.
- `json.dumps(payload, indent=4, sort_keys=True, default=str)`: the port sorts the top-level keys itself (`sort_object_keys`) and serializes through `odoo_tools::json::scriptsafe` — same separators/escaping, but compact (no indent).
- The m2m fields declared without an explicit relation (`available_model_ids`) keep empty relation/column names in the `FieldDef`, as the Python declaration does; the registry derives them.
- `evaluation_type`'s `change_default=True` has no `FieldDef` parameter and is not carried.

## Dependencies added
- none (only workspace crates: `odoo`, `odoo-orm`, `odoo-tools`)

## For the integrator
- Replace the `todo!` at `relations.rs` (`_compute_webhook_sample_payload`) with a call to the sibling unit's `webhook_sample_value` (`crate::models::ir_actions::webhook_sample_value(Some(&ttype))`, falling back to `webhook_sample_value(None)`); remove my local import of nothing — the lookup is currently a todo exactly at ir_actions.py:958.
- The `run`/`_run`/`_get_eval_context`/`_run_action_multi`/`_run_action_object_write` todos all hinge on one contract decision (contract §13: recordsets and callables cannot cross `Value`); base-ir-actions' `_get_eval_context` (ir_actions.py:127) carries the sibling todo — they should be resolved together.
- `_run_action_webhook`'s postcommit hook needs an HTTP client (Python `requests`) to actually send the payload; until then the hook logs and panics with the documented todo at commit time.
- Test harness note: the scratch unit crate was regenerated without the `tokio` dev-dependency, so the async tests drive their futures through a minimal std `block_on` (`fixtures::block_on`; every fixture future resolves on its first poll). If the unit crate later gains `#[tokio::test]`, the tests can be switched back mechanically.


## Integration pass (base-integration)
Integration pass: `_compute_webhook_sample_payload` reads the sibling unit's `webhook_sample_value` table.
