# base-ir-actions
- Crate: base (`crates/addons/base`)
- Source: `addons/base/models/ir_actions.py` L29–543 and L1401–1515
  (`IrActionsServer`, L546–1398, is unit base-ir-actions-server, fields
  included; `ir.actions.report` lives in `ir_actions_report.py`, unit
  base-ir-actions-report)
- Status: partial (4 `todo!()` call sites, see below; the record-level
  behaviours are otherwise fully ported)

## Ported
- `ir_actions.rs` (entry): module docs, `LoggerProxy` + the Python-logging
  `% args` message formatter, `VIEW_TYPES`, `WEBHOOK_SAMPLE_VALUES`
  (`webhook_sample_values()` / `webhook_sample_value()`),
  `ServerActionWithWarningsError` (`server_action_with_warnings_error()`),
  the pure helpers (`path_check_error`, `view_mode_check_error`,
  `compute_views_list`, `in_ids_domain`, `union_readable_fields`,
  `static_selection`), the readable-field constants, `defs()` (9 classes) and
  the 8 unit tests.
- `ir_actions/actions.rs`: `IrActionsActions` — meta (`_path_unique`
  constraint), 9 fields, and the methods `_check_path`, `_compute_xml_id`,
  `unlink`, `_unlink_check_home_action`, `_get_eval_context` (partial,
  `todo!`), `get_bindings`, `_get_bindings` (raw SQL + `read` + xml-id
  groups + sequence sort), `_for_xml_id` (with the
  `isinstance(..., registry['ir.actions.actions'])` check via
  `Registry::descendants`), `_get_action_dict`, `_get_readable_fields`.
- `ir_actions/act_window.rs`: `IrActionsAct_Window` — meta (`_name` +
  `_inherit='ir.actions.actions'`), 18 fields (incl. computed `views` Json,
  computed `embedded_action_ids` o2m), and `_check_model`, `_compute_views`,
  `_check_view_mode`, `_compute_embedded_actions`, `read` (safe_eval of the
  context + `get_empty_list_help`), `create` (name from
  `env[res_model]._description`), `exists` (via ormcache'd `_existing` with
  the raw `SELECT id FROM ir_act_window`), `_existing`, `_get_readable_fields`,
  `_get_action_dict` (embedded-actions detail).
- `ir_actions/act_misc.rs`: `IrActionsAct_WindowView` (5 fields, incl.
  `index='btree_not_null'`), `IrActionsAct_Window_Close` (+`type` default and
  `_get_readable_fields`), `IrActionsAct_Url` (3 fields +
  `_get_readable_fields`).
- `ir_actions/server_history.rs`: `ServerActionHistoryWizard` (transient;
  `revision` default `_default_revision`, `current_code` related,
  `_compute_code_diff` partial `todo!`, `restore_revision`),
  `IrActionsServerHistory` (`_max_entries_per_action = 100`,
  `_compute_display_name` partial `todo!`, `_gc_histories` autovacuum via
  `_read_group(..., aggregates=['id:recordset'],
  having=[('__count', '>', 100)])`).
- `ir_actions/todo.rs`: `IrActionsTodo` (`create`, `write`,
  `ensure_one_open_todo` — search offset 1 order `sequence asc, id desc`,
  `unlink` with the `base.open_menu` protection, `action_launch` partial
  `todo!`, `action_open`), `IrActionsClient` (`_compute_params` via
  `expr_eval`, `_inverse_params` via `py_repr`, `_get_readable_fields`).
- All nine Python classes set `_allow_sudo_commands = False`; ported through
  `ModelMeta::allow_sudo_commands(false)`.

## Not ported (todo!() in code)
- `IrActionsActions._get_eval_context` — ir_actions.py:127: the entries
  `'user'` (a recordset; a `Value` cannot carry one, contract §13),
  `'timezone'` (ZoneInfo), `'float_compare'`, `'b64encode'`, `'b64decode'`,
  `'BinaryBytes'`, `'Command'` need a safe_eval builtin-registry extension
  (unit tools-c). The representable entries (`uid`, `time`, `datetime`,
  `dateutil`) are built before the `todo!`.
- `ServerActionHistoryWizard._compute_code_diff` — ir_actions.py:471: needs
  `odoo.http.request` (color scheme cookie, unit http-core);
  `tools.get_diff` itself is ported in odoo-tools but is only reachable with
  the request in hand, so the diff branch is the `todo!`.
- `IrActionsServerHistory._compute_display_name` — ir_actions.py:495: needs
  `tools.get_lang` (unit tools-a, `env['res.lang']` lookup) and
  `babel.dates.format_datetime` (babel is not ported). The
  `display_name = False` pass and the `filtered('create_date')` loop shape
  are ported.
- `IrActionsTodo.action_launch` — ir_actions.py:1464:
  `safe_eval(result['context'], {'user': self.env.user})` — the eval context
  carries the user recordset (contract §13). Everything up to
  `result.setdefault('context', '{}')` is ported; the `res_id` extraction and
  `disable_log` lines are described in the `todo!` message.

## Dropped (no Rust equivalent needed)
- `IrActionsReportAction` — not in this unit's Python line range (defined in
  `ir_actions_report.py`, unit base-ir-actions-report).
- `IrActionsAct_WindowView._unique_mode_per_action` —
  `models.UniqueIndex('(act_window_id, view_mode)')`: `ModelDef` carries SQL
  constraints only; the ORM has no surface to declare a per-model index yet
  (`model_classes::collect_table_objects` builds `TableObject`s from
  `meta.sql_constraints` exclusively). For the integrator: add an index
  declaration to `ModelMeta`/`ModelDef` and re-declare it here
  (ir_actions.py:398).
- Python doctests/examples of this file — there are none.

## Deviations from the Python behaviour
- `_get_readable_fields` returns a Python `set`; the port returns an ordered
  `Value::Array` (base order first, subclass extras appended in their
  set-literal order). `_get_action_dict` filters with `retain` on that list.
- `_get_bindings` returns `frozendict`/tuples in Python; the port returns an
  `Object` and `Value::Array`s (same key/value contents, JSON-friendly).
- `LoggerProxy.exception` logs at ERROR without the traceback: the `log`
  crate has no traceback channel (Python passed `exc_info=True`).
  `stack_info`/`exc_info` parameters are dropped accordingly.
- The log message formatter mirrors Python logging exactly, including its
  quirk of not formatting at all when no args are passed
  (`if self.args: msg = msg % args`).
- `IrActionsTodo.unlink` catches `OdooError::Internal` where Python caught
  `ValueError`: the ported `Environment::ref_` raises the internal error for
  a missing xmlid (Python's `env.ref` raises `ValueError`).
- `IrActionsAct_Window.embedded_action_ids` is declared as a
  `FieldDef::one2many` with an empty inverse name: the Python
  `fields.One2many('ir.embedded.actions', compute=...)` passes no
  `inverse_name` either (computed, non-stored o2m).
- `IrActionsAct_Window.exists()`/`get_bindings()` call the ormcache'd
  methods `_existing`/`_get_bindings` through `Records::call`; the ormcache
  dispatch wrapper is wired in `Records::call` since the crate-level ORM
  integration (a18d038c: the call goes through `OrmCache::lookup`), so those
  calls work at run time on a registry whose `registry_caches` were set up by
  `setup_signaling`. The decorator flags themselves are registered faithfully.

## Dependencies added
- none (everything comes from the crate's existing dependency list: odoo,
  odoo-tools, odoo-orm, regex, log).

## Tests
- 8 unit tests in `ir_actions.rs`, all pure (no database): log-message
  formatting, `_check_path` rules, `_check_view_mode` rules, the
  `_compute_views` list algorithm (4 cases), `WEBHOOK_SAMPLE_VALUES` table
  and lookups, the four readable-field sets, `defs()` shape (names,
  descriptions, tables, orders, rec_names, transient, inherits, path
  constraint) and the field lists/comodel/selection shapes.
- `base/tests/test_ir_actions.py` is entirely `TransactionCase`
  (PostgreSQL) — none of its cases can run without a database; the pure
  logic they exercise is covered by the tests above. Not ported (needs DB).

## For the integrator
- The entry file declares its submodules with explicit `#[path =
  "ir_actions/…"]`: required because the unit scratch crate loads
  `ir_actions.rs` through `#[path]`, which changes the submodule resolution
  directory; in the real crate the same relative paths point at
  `src/models/ir_actions/*.rs` unchanged.
- `LoggerProxy`, `server_action_with_warnings_error()`,
  `webhook_sample_value()`/`webhook_sample_values()` are exported for unit
  base-ir-actions-server (`_get_eval_context` puts `'_logger': LoggerProxy`
  at ir_actions.py:1169; `_run` raises the warnings error at
  ir_actions.py:1220; `_compute_webhook_sample_payload` reads the sample
  table at ir_actions.py:958). Until the server unit is integrated, its
  references stay `todo!("... (unit base-ir-actions-server)")`.
- The safe_eval eval-context gap (recordsets/callables not representable)
  blocks `_get_eval_context` and `IrActionsTodo.action_launch`: a
  record-reference marker in odoo-tools safe_eval (unit tools-c) is the
  proper fix, then remove the two `todo!`s.
- `_compute_display_name` needs `tools.get_lang` (unit tools-a) and a
  `babel.dates.format_datetime` equivalent; `_compute_code_diff` needs
  `odoo_http::root::request()` (unit http-core) for the color-scheme cookie.
- The ormcache call-dispatch wrapper (unit orm-core) is needed for
  `_get_bindings`/`_existing` to work through `Records::call`.
- If the ORM gains a per-model index declaration (see Dropped), restore
  `_unique_mode_per_action` on `ir.actions.act_window.view`.
