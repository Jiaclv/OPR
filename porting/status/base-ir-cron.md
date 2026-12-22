# base-ir-cron
- Crate: odoo_addon_base
- Source: addons/base/models/ir_cron.py (all, 967 lines)
- Status: partial

## Ported
- ir_cron.rs: module constants (`BASE_VERSION` via the crate's embedded
  manifest.json + `Manifest::from_manifest_dict`, `MAX_FAIL_TIME`,
  `MIN_RUNS_PER_JOB`, `MIN_TIME_PER_JOB`, `CONSECUTIVE_TIMEOUT_FOR_FAILURE`,
  `MIN_FAILURE_COUNT_BEFORE_DEACTIVATION`, `MIN_DELTA_BEFORE_DEACTIVATION`,
  `ODOO_NOTIFY_FUNCTION` as `odoo_notify_function()`), `_intervalTypes` as
  `interval_delta`, `CompletionStatus`, `BadVersion` / `BadModuleState`,
  `truncate_micros`, `monotonic_secs`; the three model classes `IrCron`
  (all 11 fields, the `_check_strictly_positive_interval` constraint,
  `_inherits ir.actions.server`, `_allow_sudo_commands = False`), `IrCronTrigger`,
  `IrCronProgress` with all their `@api.autovacuum` GC methods; the model
  methods `_compute_cron_name`, `create` (usage + ODOO_NOTIFY_CRON_CHANGES
  postcommit hook), `default_get` (default_state='code' on the super call),
  `method_direct_trigger` (prologue; see todo), `_notify_admin`,
  `_update_failure_count` (with the extracted decision body
  `compute_failure_update`), `_clear_schedule`, `_reschedule_later` (with the
  extracted pure nextcall loop `reschedule_next_call`, user-timezone wall-clock
  arithmetic, fold=0 DST semantics), `_reschedule_asap`, `_callback`,
  `write` (lock_for_update + LockError -> UserError), `_unlink_unless_running`,
  `toggle`, `_trigger` (normalization + extracted `coalesce_at_list`),
  `_trigger_list`, `_notifydb` (pg_notify/ODOO_NOTIFY_FUNCTION through
  `odoo_tools::sql`), `_add_progress`, `_notify_progress` (deprecated marker
  dropped), `_commit_progress`, `_rollback_progress`,
  `action_open_parent_action`, `action_open_scheduled_action`, and the
  worker functions `_process_jobs` / `_process_jobs_loop` / `_check_version` /
  `_check_modules_state` / `_get_ready_sql_condition` / `_get_all_ready_jobs`
  / `_process_job` / `_run_job` (with the extracted decision table
  `run_loop_outcome`) as free async functions with the Python SQL verbatim.
- Tests: `test_completion_status_values`, `test_interval_delta`,
  `test_reschedule_next_call` (expectations computed with Python
  `dateutil.relativedelta`, incl. the Europe/Brussels timezone case),
  `test_trigger_coalesce` (the 4 coalescing cases of
  `TestIrCronTriggerCoalescing` frozen at 1999-09-30 10:32),
  `test_run_loop_outcome` (the `match (success, done, remaining)` table),
  `test_compute_failure_update` (threshold/throttle/deactivation cases),
  `test_check_version_bad_module_state`,
  `test_get_ready_sql_condition`, `test_get_all_ready_jobs_empty`,
  `test_write_locked_job_is_a_user_error` — all on a `Cursor::null`
  environment; `#[ignore = "needs PostgreSQL"]`: `test_acquire_processed_job`,
  `test_cron_direct_trigger`.

## Not ported (todo!() in code)
- `_acquire_one_job` — needs PostgreSQL row locking (`FOR NO KEY UPDATE SKIP
  LOCKED`); the structure and the exact SQL are kept, execution is
  `todo!()` with "needs PostgreSQL" (ir_cron.py:311).
- `method_direct_trigger` — after the (todo'd) job acquisition it needs a
  log-capture facility (`ListLogHandler`, Python `logging.Handler` +
  contextvars) to report the exception through `serialize_exception`
  (ir_cron.py:170).
- `_check_modules_state` tail — `modules.loading.reset_modules_state(cr)` +
  commit (unit modules-loading) (ir_cron.py:282).

## Dropped (no Rust equivalent needed)
- `ListLogHandler` — Python logging.Handler machinery (see the todo above).
- `contextvars.copy_context().run(...)` in `_process_jobs_loop` — Python
  context isolation; each job already runs on its own cursor/environment.
- `threading.current_thread().dbname` set/del in `_process_jobs` — threading
  bookkeeping.
- `execute(..., log_exceptions=False)` flags — the port's cursor owns its
  error logging.
- `@deprecated("Since 19.0, use _commit_progress")` on `_notify_progress` —
  the Python deprecation-warning machinery; the method itself is ported.
- `completion API note`: Python `datetime.now()` in `_check_modules_state`
  and the GC methods is ported as `Local::now().naive_local()` (local time,
  as written in the source).

## Deviations from the Python behaviour
- The Python `@staticmethod` worker functions taking a raw `BaseCursor`
  (`_process_jobs`, `_process_jobs_loop`, `_check_version`,
  `_check_modules_state`, `_get_ready_sql_condition`, `_get_all_ready_jobs`,
  `_acquire_one_job`) and the `@classmethod`s (`_process_job`, `_run_job`)
  are plain pub async functions of this module with the Python names — a
  `Cursor` cannot travel through the dynamic calling convention. They are not
  registered on the model (see "For the integrator" for the override seam).
- `_add_progress` returns only the progress recordset; `_run_job` injects
  `ir_cron_progress_id` into the cron's context (a `Ret` cannot carry two
  recordsets).
- `_trigger` coalescing rounds in UTC; Python's naive
  `datetime.timestamp()` rounds in local time. Identical boundaries for any
  whole-minute timezone offset (all real timezones).
- `_process_job` snapshots the job dict into a `Value` after `_run_job`
  (Python shares one mutated dict); `_run_job` mutates `active` in place like
  Python.
- `_reschedule_later` resolves the timezone from the context key `tz`, else
  `env.tz_of_record()` (exactly `fields.Datetime.context_timestamp`'s rule).
- `_notifydb` is invoked from postcommit callbacks through the dynamic
  `env.model("ir.cron").call("_notifydb", ..)` so overrides keep working.
- `search` on the GC methods passes `Some("")` as the (unused) order — the
  port's typed wrapper has no `None`-order default difference in behaviour.
- `toggle` returns `Ret::None` after `write` (Python returns the `None` that
  `write` returns); the neutralized/lock paths return `True` as in Python.
- `BASE_VERSION` reads the manifest embedded by the crate scaffold
  (`manifest.json`, currently `"1.3"` -> adapted `"20.0.1.3"`), the same
  `adapt_version` normalization `_load_manifest` applies in Python.

## Dependencies added
- none beyond the unit crate's existing list (uses `chrono-tz`, `log`,
  `serde_json`, `odoo-http` — all already declared).

## For the integrator
- Override seam: Python lets other modules override `_process_job` /
  `_acquire_one_job` / `_callback` on `ir.cron`; `_callback` is a model
  method (dispatched, fine), but `_process_job`/`_acquire_one_job` are free
  functions here because of the `Cursor` parameter. When a real scheduler
  module is ported, either keep calling these functions or add a
  cursor-aware seam in the ORM.
- `_acquire_one_job` and `method_direct_trigger` need the PostgreSQL
  row-lock cursor (`FOR NO KEY UPDATE SKIP LOCKED`) — the honest `todo!()`s
  sit at the execution points with the full SQL kept.
- The direct trigger needs a log-capture facility replacing
  `ListLogHandler` (e.g. a thread-local ERROR-record buffer in
  `odoo::logging`) before `serialize_exception` (already imported and
  available in `odoo-http`) can be wired into the `display_exception`
  action.
- `env._(...)` translations of the `_notify_admin` messages are ported as
  the English template strings (`Environment::translate` is still a
  `todo!` of the translations unit).
