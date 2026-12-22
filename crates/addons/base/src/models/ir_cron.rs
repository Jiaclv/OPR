//! Port of `odoo/addons/base/models/ir_cron.py` (unit base-ir-cron).
//!
//! `IrCron` describes cron jobs (also called actions or tasks); `IrCronTrigger`
//! and `IrCronProgress` hold the triggers and the progress records of the
//! jobs. The cron-worker machinery of the Python file is split in the port
//! between:
//!
//! - the *model methods* (`_update_failure_count`, `_reschedule_later`,
//!   `_callback`, `write`, `_trigger`, `_commit_progress`, ...), ported with
//!   the calling convention like every model method;
//! - the *worker functions* (the Python `@staticmethod`s taking a raw
//!   `BaseCursor`: `_process_jobs`, `_process_jobs_loop`, `_check_version`,
//!   `_check_modules_state`, `_get_ready_sql_condition`, `_get_all_ready_jobs`,
//!   `_acquire_one_job`) -- a `Cursor` cannot travel through the dynamic
//!   calling convention, so they are plain async functions of this module with
//!   the Python names (see the status file, "Deviations": overriding
//!   `_process_job` from another module needs an integrator seam).
//!
//! `_acquire_one_job` needs PostgreSQL row locking (`FOR NO KEY UPDATE SKIP
//! LOCKED`); it keeps its structure (the exact SQL of the Python source) and
//! is a `todo!()` -- as is the direct trigger, which reports failures through a
//! pluggable logging handler (`ListLogHandler`, Python `logging` machinery).

use std::sync::{Arc, LazyLock};

use chrono::{Local, NaiveDateTime, Offset as _, TimeZone as _, Timelike as _};
use chrono_tz::Tz;

use odoo::config;
use odoo::prelude::*;
use odoo::sql_db::{self, BoxFuture, Cursor};

use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::fields_temporal::{datetime_now, datetime_to_datetime};
// `use odoo_orm::method;` also brings the `method!` macro into scope (it is
// `#[macro_export]`ed at the crate root).
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

use odoo_tools::constants::GC_UNLINK_LIMIT;
use odoo_tools::date_utils::{DateLike as _, RelativeDelta};
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

/// The logger target of the Python module (`_logger = logging.getLogger(__name__)`).
const TARGET: &str = "odoo.addons.base.models.ir_cron";

/// `BASE_VERSION = Manifest.for_addon('base')['version']`: the (adapted)
/// version of the `base` manifest, the version the databases are compared
/// against. The manifest is the one embedded by the scaffold of this crate,
/// like the Python reads the addon manifest of the source tree.
pub static BASE_VERSION: LazyLock<String> = LazyLock::new(|| {
    let content: Object = serde_json::from_str(include_str!("../../manifest.json"))
        .expect("manifest.json is a dict");
    odoo_orm::addon::Manifest::from_manifest_dict("base", &content)
        .expect("base manifest")
        .version
});

/// `MAX_FAIL_TIME = timedelta(hours=5)`  # chosen with a fair roll of the dice
pub static MAX_FAIL_TIME: LazyLock<TimeDelta> = LazyLock::new(|| TimeDelta::from_hours(5));
/// `MIN_RUNS_PER_JOB = 10`
pub const MIN_RUNS_PER_JOB: i64 = 10;
/// `MIN_TIME_PER_JOB = 120`  # seconds
pub const MIN_TIME_PER_JOB: i64 = 120;
/// `CONSECUTIVE_TIMEOUT_FOR_FAILURE = 3`
pub const CONSECUTIVE_TIMEOUT_FOR_FAILURE: i64 = 3;
/// `MIN_FAILURE_COUNT_BEFORE_DEACTIVATION = 5`
pub const MIN_FAILURE_COUNT_BEFORE_DEACTIVATION: i64 = 5;
/// `MIN_DELTA_BEFORE_DEACTIVATION = timedelta(days=7)`
pub static MIN_DELTA_BEFORE_DEACTIVATION: LazyLock<TimeDelta> =
    LazyLock::new(|| TimeDelta::from_days(7));
// crons must satisfy both minimum thresholds before deactivation

/// `ODOO_NOTIFY_FUNCTION = os.getenv('ODOO_NOTIFY_FUNCTION', 'pg_notify')`:
/// custom function to call instead of default PostgreSQL's `pg_notify`.
pub fn odoo_notify_function() -> String {
    std::env::var("ODOO_NOTIFY_FUNCTION").unwrap_or_else(|_| "pg_notify".to_string())
}

/// `os.getenv('ODOO_NOTIFY_CRON_CHANGES')` is truthy.
fn notify_cron_changes() -> bool {
    std::env::var("ODOO_NOTIFY_CRON_CHANGES").is_ok_and(|value| !value.is_empty())
}

/// `time.monotonic()`: seconds since an arbitrary process-wide start point.
fn monotonic_secs() -> f64 {
    static PROCESS_START: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
    PROCESS_START.elapsed().as_secs_f64()
}

/// `datetime.now().replace(microsecond=0)` / `cr.now().replace(microsecond=0)`.
fn truncate_micros(dt: NaiveDateTime) -> NaiveDateTime {
    dt.with_nanosecond(0).expect("zero nanoseconds is a valid time")
}

/// `BadVersion`: the code version does not match the database version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadVersion;

/// `BadModuleState`: a module is installing or upgrading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadModuleState;

/// The errors the worker functions raise; `_process_jobs` catches them (plus
/// the `psycopg2` errors that travel as [`OdooError::Sql`]).
#[derive(Debug, PartialEq)]
enum ProcessError {
    BadVersion,
    BadModuleState,
    Odoo(OdooError),
}

impl From<OdooError> for ProcessError {
    fn from(e: OdooError) -> ProcessError {
        ProcessError::Odoo(e)
    }
}

/// Whether the error is `psycopg2.errors.UndefinedTable` (SQLSTATE 42P01).
fn is_undefined_table(e: &OdooError) -> bool {
    matches!(e, OdooError::Sql(sql) if sql.code == "42P01")
}

/// Whether the error is a `psycopg2.ProgrammingError` (SQLSTATE class 42).
fn is_programming_error(e: &OdooError) -> bool {
    matches!(e, OdooError::Sql(sql) if sql.code.starts_with("42"))
}

/// Whether the error is a `psycopg2.extensions.TransactionRollbackError`.
fn is_transaction_rollback(e: &OdooError) -> bool {
    matches!(e, OdooError::Sql(sql) if sql.is_concurrency_error())
}

/// `_intervalTypes`: the `relativedelta` of one interval, by unit name.
fn interval_delta(interval_type: &str, interval_number: i64) -> OdooResult<RelativeDelta> {
    match interval_type {
        "days" => Ok(RelativeDelta::days(interval_number)),
        "hours" => Ok(RelativeDelta::hours(interval_number)),
        // 'weeks': lambda interval: relativedelta(days=7 * interval)
        "weeks" => Ok(RelativeDelta::days(7 * interval_number)),
        "months" => Ok(RelativeDelta::months(interval_number)),
        "minutes" => Ok(RelativeDelta::minutes(interval_number)),
        other => Err(OdooError::internal(format!("unknown interval type {other:?}"))),
    }
}

/// `CompletionStatus` (a Python `StrEnum`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionStatus {
    /// `FULLY_DONE = 'fully done'`.
    FullyDone,
    /// `PARTIALLY_DONE = 'partially done'`.
    PartiallyDone,
    /// `FAILED = 'failed'`.
    Failed,
}

impl CompletionStatus {
    /// The string value of the enum member (`StrEnum`).
    pub fn as_str(self) -> &'static str {
        match self {
            CompletionStatus::FullyDone => "fully done",
            CompletionStatus::PartiallyDone => "partially done",
            CompletionStatus::Failed => "failed",
        }
    }

    /// The member of the given string value (Python compares/switches on the
    /// enum; the dynamic calling convention carries the string value).
    pub fn from_status_str(status: &str) -> OdooResult<CompletionStatus> {
        match status {
            "fully done" => Ok(CompletionStatus::FullyDone),
            "partially done" => Ok(CompletionStatus::PartiallyDone),
            "failed" => Ok(CompletionStatus::Failed),
            other => Err(OdooError::internal(format!("unknown completion status {other:?}"))),
        }
    }
}

impl std::fmt::Display for CompletionStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Extract a `Value` out of a `Ret`, for the dynamic calls below.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None | Ret::Records(_) => {
            Err(OdooError::internal(format!("{what} did not return a value")))
        }
    }
}

/// Extract a `Records` out of a `Ret`, for the dynamic calls below.
fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None | Ret::Value(_) => {
            Err(OdooError::internal(format!("{what} did not return a recordset")))
        }
    }
}

/// The id of a job dict field (`job['id']`, `job['user_id']`, ...), with the
/// `KeyError` equivalent of the Python source.
fn job_id_field(job: &Object, field: &str) -> OdooResult<i64> {
    job.get(field)
        .and_then(Value::as_i64)
        .ok_or_else(|| OdooError::internal(format!("job has no {field:?}")))
}

/// The postcommit callback Python registers as `cr.postcommit.add(self._notifydb)`.
fn notifydb_callback(env: Environment) -> impl FnOnce() -> BoxFuture<'static, OdooResult<()>> + Send + 'static
{
    move || {
        let env = env;
        Box::pin(async move {
            // Python registers the bound method `self._notifydb`; the port calls
            // it by name so overrides keep working.
            env.model("ir.cron").call("_notifydb", &[], &Object::new()).await?;
            Ok(())
        })
    }
}

/// `IrCron` (`models.Model`): model describing cron jobs (also called actions
/// or tasks).
pub struct IrCron;

impl ModelDef for IrCron {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.cron") // _name
            .description("Scheduled Action") // _description
            .order("cron_name, id") // _order
            .allow_sudo_commands(false) // _allow_sudo_commands = False
            .inherits(&[("ir.actions.server", "ir_actions_server_id")]) // _inherits
            // `_check_strictly_positive_interval = models.Constraint(...)`
            .sql_constraint(SqlConstraint::new(
                "check_strictly_positive_interval",
                "CHECK(interval_number > 0)",
                "The interval number must be a strictly positive number.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("ir_actions_server_id", "ir.actions.server")
                .string("Server action")
                .index(true)
                .delegate()
                .ondelete("restrict")
                .required(true),
            FieldDef::char("cron_name")
                .string("Name")
                .compute("_compute_cron_name")
                .store(true),
            FieldDef::many2one("user_id", "res.users")
                .string("Scheduler User")
                .default("_default_user_id")
                .required(true),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::integer("interval_number")
                .default(v!(1))
                .help("Repeat every x.")
                .required(true)
                .aggregator("avg"),
            FieldDef::selection(
                "interval_type",
                SelectionSpec::Static(vec![
                    ("minutes".to_string(), "Minutes".to_string()),
                    ("hours".to_string(), "Hours".to_string()),
                    ("days".to_string(), "Days".to_string()),
                    ("weeks".to_string(), "Weeks".to_string()),
                    ("months".to_string(), "Months".to_string()),
                ]),
            )
            .string("Interval Unit")
            .default(v!("months"))
            .required(true),
            FieldDef::datetime("nextcall")
                .string("Next Execution Date")
                .required(true)
                .default("_default_nextcall")
                .help("Next planned execution date for this job."),
            FieldDef::datetime("lastcall")
                .string("Last Execution Date")
                .help("Previous time the cron ran successfully, provided to the job through the context on the `lastcall` key"),
            // Python: `aggregator=None` is the default of a fresh field
            FieldDef::integer("priority")
                .default(v!(5))
                .help("The priority of the job, as an integer: 0 means higher priority, 10 means lower priority."),
            FieldDef::integer("failure_count")
                .default(v!(0))
                .help("The number of consecutive failures of this job. It is automatically reset on success."),
            FieldDef::datetime("first_failure_date")
                .string("First Failure Date")
                .help("The first time the cron failed. It is automatically reset on success."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_cron_name", _compute_cron_name)
                .depends(&["ir_actions_server_id.name"]),
            Method::new("create", create).create_multi(),
            Method::new("default_get", default_get),
            Method::new("method_direct_trigger", method_direct_trigger),
            Method::new("_notify_admin", _notify_admin),
            Method::new("_update_failure_count", _update_failure_count).model(),
            Method::new("_clear_schedule", _clear_schedule).model(),
            Method::new("_reschedule_later", _reschedule_later).model(),
            Method::new("_reschedule_asap", _reschedule_asap).model(),
            Method::new("_callback", _callback),
            Method::new("write", write),
            Method::new("_unlink_unless_running", _unlink_unless_running).ondelete(false),
            Method::new("toggle", toggle).model(),
            Method::new("_trigger", _trigger),
            Method::new("_trigger_list", _trigger_list),
            Method::new("_notifydb", _notifydb).model(),
            Method::new("_add_progress", _add_progress),
            // Python: decorated with @deprecated("Since 19.0, use _commit_progress")
            Method::new("_notify_progress", _notify_progress),
            Method::new("_commit_progress", _commit_progress).model(),
            Method::new("_rollback_progress", _rollback_progress).model(),
            Method::new("action_open_parent_action", action_open_parent_action),
            Method::new("action_open_scheduled_action", action_open_scheduled_action),
            // The Python field defaults (`default=lambda self: ...`)
            Method::new("_default_user_id", _default_user_id).model(),
            Method::new("_default_nextcall", _default_nextcall).model(),
        ]
    }
}

method! {
    /// `@api.depends('ir_actions_server_id.name') def _compute_cron_name(self)`.
    async fn _compute_cron_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for cron in recs.with_context(vals! {"lang": "en_US"}).iter() {
            let server = cron.recs("ir_actions_server_id").await?;
            let name = if server.is_empty() { null } else { server.get("name").await? };
            cron.set("cron_name", name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `@api.model_create_multi def create(self, vals_list)`.
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut vals_list: Vec<Object> = vals_list
            .into_iter()
            .map(|vals| Object::from_value(&vals))
            .collect::<OdooResult<Vec<_>>>()?;
        for vals in &mut vals_list {
            vals.insert("usage".to_string(), v!("ir_cron"));
        }
        if notify_cron_changes() {
            recs.env().cr().postcommit.add(notifydb_callback(recs.env().clone()));
        }
        let vals_list = Value::Array(vals_list.into_iter().map(Value::Object).collect());
        cx.call_super(recs, &[vals_list], kwargs).await
    }
}

method! {
    /// `@api.model def default_get(self, fields)`: only 'code' state is
    /// supported for cron job so set it as default.
    async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_list: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        let _ = field_list;
        if recs.env().context().get("default_state").is_none() {
            let model = recs.with_context(vals! {"default_state": "code"});
            // Python: `super(IrCron, model).default_get(fields)` -- the next
            // implementation runs on the context-extended recordset.
            return cx.call_super(&model, args, kwargs).await;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `method_direct_trigger(self)`: run the CRON job in the current (HTTP)
    /// thread.
    ///
    /// The job is still ran as it would be by the scheduler: a new cursor
    /// is used for the execution of the job.
    ///
    /// :raises UserError: when the job is already running
    async fn method_direct_trigger(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        recs.browse(()).check_access("write").await?;
        // cron will be run in a separate transaction, flush before and
        // invalidate because data will be changed by that transaction
        recs.env().invalidate_all(true).await?;
        let cron_cr = recs.env().cr().clone();
        let job_id = recs.id()?.as_i64().ok_or_else(|| {
            OdooError::internal("method_direct_trigger requires a database record")
        })?;
        let job = acquire_one_job(&cron_cr, job_id, true).await?;
        if job.is_none() {
            let name = recs.get("name").await?.to_string();
            return Err(OdooError::user(format!("Job '{name}' already executing")));
        }
        // Python: `with ListLogHandler(_logger, logging.ERROR) as capture:` -- the
        // ERROR logs of the run are captured to report the exception to the
        // client (`display_exception` client action, data from
        // `odoo.http.dispatcher.serialize_exception`). The port has no
        // pluggable logging handler (Python logging machinery).
        todo!(
            "TODO(port): ir_cron.py:170 needs a log-capture facility \
             (ListLogHandler, Python logging.Handler) for the direct-trigger \
             exception report"
        );
    }
}

/// `_process_jobs(db_name)`: execute every job ready to be run on this
/// database (a Python `@staticmethod`, the scheduler's entry point).
///
/// The `psycopg2.ProgrammingError` is re-raised, like in Python; the other
/// errors are logged.
pub async fn process_jobs(db_name: &str) -> Result<(), OdooError> {
    match process_jobs_impl(db_name).await {
        Ok(()) => Ok(()),
        Err(ProcessError::BadVersion) => {
            log::warn!(
                target: TARGET,
                "Skipping database {db_name} as its base version is not {}.",
                *BASE_VERSION,
            );
            Ok(())
        }
        Err(ProcessError::BadModuleState) => {
            log::warn!(
                target: TARGET,
                "Skipping database {db_name} because of modules to install/upgrade/remove.",
            );
            Ok(())
        }
        Err(ProcessError::Odoo(e)) => {
            if is_undefined_table(&e) {
                // The table ir_cron does not exist; this is probably not an OpenERP database.
                log::warn!(target: TARGET, "Tried to poll an undefined table on database {db_name}.");
                Ok(())
            } else if is_programming_error(&e) {
                // Python: except psycopg2.ProgrammingError: raise
                Err(e)
            } else {
                log::warn!(target: TARGET, "Exception in cron: {e}");
                Ok(())
            }
        }
    }
}

/// The body of [`process_jobs`].
async fn process_jobs_impl(db_name: &str) -> Result<(), ProcessError> {
    let db = sql_db::db_connect(db_name, false, false)?;
    let cron_cr = db.cursor(Some(false)).await?;
    check_version(&cron_cr).await?;
    let jobs = get_all_ready_jobs(&cron_cr).await?;
    if jobs.is_empty() {
        return Ok(());
    }
    check_modules_state(&cron_cr, &jobs).await?;
    let job_ids: Vec<i64> =
        jobs.iter().filter_map(|job| job.get("id").and_then(Value::as_i64)).collect();
    process_jobs_loop(&cron_cr, &job_ids).await?;
    Ok(())
}

/// `_process_jobs_loop(cron_cr, *, job_ids=())`: process ready jobs to run on
/// this database.
///
/// The `cron_cr` is used to lock the currently processed job and released
/// by committing after each job.
async fn process_jobs_loop(cron_cr: &Cursor, job_ids: &[i64]) -> Result<(), ProcessError> {
    for job_id in job_ids {
        let job = match acquire_one_job(cron_cr, *job_id, false).await {
            // Python catches psycopg2 TransactionRollbackError: roll back and skip
            Err(e) if is_transaction_rollback(&e) => {
                cron_cr.rollback().await?;
                log::debug!(target: TARGET, "job {job_id} has been processed by another worker, skip");
                continue;
            }
            Err(e) => return Err(e.into()),
            Ok(job) => job,
        };
        let Some(mut job) = job else {
            log::debug!(target: TARGET, "job {job_id} is being processed by another worker, skip");
            continue;
        };
        log::debug!(target: TARGET, "job {job_id} acquired");
        // take into account overridings of _process_job() on that database,
        // check_signaling -- Python: `registry[IrCron._name]._process_job`.
        // DEVIATION: the port calls the local function; dispatching to an
        // override needs an integrator seam (a cursor cannot travel through
        // the dynamic calling convention).
        let registry = Registry::get_or_new(cron_cr.dbname())?;
        // run each job in an insolated context from other jobs
        // (Python: contextvars.copy_context().run(...) -- no contextvars in the port)
        process_job(&registry, cron_cr, &mut job).await?;
        cron_cr.commit().await?;
        log::debug!(target: TARGET, "job {job_id} updated and released");
    }
    Ok(())
}

/// `_check_version(cron_cr)`: ensure the code version matches the database
/// version.
async fn check_version(cr: &Cursor) -> Result<(), ProcessError> {
    cr.execute(
        "
            SELECT latest_version
            FROM ir_module_module
             WHERE name='base'
        ",
        &[],
    )
    .await?;
    let Some(row) = cr.fetchone().await? else {
        return Err(ProcessError::BadModuleState);
    };
    let version = row.first().cloned().unwrap_or(null);
    if version.is_null() {
        return Err(ProcessError::BadModuleState);
    }
    if version.as_str() != Some(BASE_VERSION.as_str()) {
        return Err(ProcessError::BadVersion);
    }
    Ok(())
}

/// `_check_modules_state(cr, jobs)`: ensure no module is installing or
/// upgrading.
async fn check_modules_state(cr: &Cursor, jobs: &[Object]) -> Result<(), ProcessError> {
    cr.execute(
        "
            SELECT COUNT(*)
            FROM ir_module_module
            WHERE state LIKE %s
        ",
        &[v!("to %")],
    )
    .await?;
    let Some(row) = cr.fetchone().await? else {
        return Err(ProcessError::BadModuleState);
    };
    let changes = row.first().cloned().unwrap_or(null);
    if !changes.is_truthy() {
        return Ok(());
    }

    if jobs.is_empty() {
        return Err(ProcessError::BadModuleState);
    }

    // use the max(job['nextcall'], job['write_date']) to avoid the cron
    // reset_module_state for an ongoing module installation process
    // right after installing a module with an old 'nextcall' cron in data
    let mut oldest: Option<NaiveDateTime> = None;
    for job in jobs {
        let nextcall = datetime_to_datetime(job.get("nextcall").unwrap_or(&null))?
            .ok_or_else(|| OdooError::internal("job has no nextcall"))?;
        let write_date = datetime_to_datetime(job.get("write_date").unwrap_or(&null))?;
        // Python: `job['write_date'] or job['nextcall']`
        let job_oldest = match write_date {
            Some(write_date) if write_date > nextcall => write_date,
            _ => nextcall,
        };
        oldest = Some(match oldest {
            Some(current) => current.min(job_oldest),
            None => job_oldest,
        });
    }
    let oldest = oldest.expect("jobs is not empty");
    // Python: `datetime.now() - oldest` (local time, as written)
    if Local::now().naive_local() - oldest < MAX_FAIL_TIME.to_chrono() {
        return Err(ProcessError::BadModuleState);
    }

    // the cron execution failed around MAX_FAIL_TIME * 60 times (1 failure
    // per minute for 5h) in which case we assume that the crons are stuck
    // because the db has zombie states and we force a call to
    // reset_module_states.
    // Python: from odoo.modules.loading import reset_modules_state;
    // reset_modules_state(cr); cr.commit()
    todo!(
        "TODO(port): ir_cron.py:282 uses modules.loading.reset_modules_state \
         (unit modules-loading)"
    );
}

/// `_get_ready_sql_condition(cr)`: the SQL condition selecting the jobs that
/// are ready to run.
async fn get_ready_sql_condition(cr: &Cursor) -> OdooResult<SQL> {
    let now = cr.now().await?;
    SQL::format_named(
        "
            active IS TRUE
            AND (nextcall <= %(now)s
                OR id IN (
                    SELECT cron_id
                    FROM ir_cron_trigger
                    WHERE call_at <= %(now)s
                )
            )
        ",
        &vals! {"now": Value::Datetime(now)},
    )
}

/// `_get_all_ready_jobs(cr)`: return a list of all jobs that are ready to be
/// executed.
async fn get_all_ready_jobs(cr: &Cursor) -> OdooResult<Vec<Object>> {
    let condition = get_ready_sql_condition(cr).await?;
    let query = SQL::format(
        "
            SELECT *
            FROM ir_cron
            WHERE %s
            ORDER BY failure_count, priority, id
        ",
        [SqlArg::Sql(condition)],
    )?;
    cr.dictfetchall_sql(&query).await
}

/// `_acquire_one_job(cr, job_id, *, include_not_ready=False)`: acquire for
/// update the job with id ``job_id``.
///
/// The job should not have been processed yet by the current
/// worker. Another worker may process the job again, may that job
/// become ready again quickly enough (e.g. self-triggering, high
/// frequency, or partially done jobs).
///
/// Note: It is possible that this function raises a
///       `psycopg2.errors.SerializationFailure` in case the job
///       has been processed in another worker. In such case it is
///       advised to roll back the transaction and to go on with the
///       other jobs.
///
/// The query must make sure that (i) two cron workers cannot
/// process a given job at a same time. The query must also make
/// sure that (ii) a job already processed in another worker
/// should not be processed again by this one (or at least not
/// before the job becomes ready again).
///
/// (i) is implemented via `FOR NO KEY UPDATE SKIP LOCKED`, each
/// worker just acquire one available job at a time and lock it so
/// the other workers don't select it too.
/// (ii) is implemented via the `WHERE` statement, when a job has
/// been processed and is fully done, its nextcall is updated to a
/// date in the future and the optional triggers are removed. In
/// case a job has only been partially done, the job is left ready
/// to be acquired again by another cron worker.
///
/// An `UPDATE` lock type is the strongest row lock, it conflicts
/// with ALL other lock types. Among them the `KEY SHARE` row lock
/// which is implicitly acquired by foreign keys to prevent the
/// referenced record from being removed while in use. Because we
/// never delete acquired cron jobs, foreign keys are safe to
/// concurrently reference cron jobs. Hence, the `NO KEY UPDATE`
/// row lock is used, it is a weaker lock that does conflict with
/// everything BUT `KEY SHARE`.
///
/// Learn more: <https://www.postgresql.org/docs/current/explicit-locking.html#LOCKING-ROWS>
async fn acquire_one_job(
    cr: &Cursor,
    job_id: i64,
    include_not_ready: bool,
) -> OdooResult<Option<Object>> {
    let mut where_clause = SQL::format("id = %s", [SqlArg::Value(Value::Int(job_id))])?;
    if !include_not_ready {
        where_clause = SQL::format(
            "%s AND %s",
            [SqlArg::Sql(where_clause), SqlArg::Sql(get_ready_sql_condition(cr).await?)],
        )?;
    }
    // Python builds the query with the named parameters `cron_id=` and
    // `where=` (a nested SQL object); the port splices them positionally.
    let _query = SQL::format(
        "
            WITH last_cron_progress AS (
                SELECT id as progress_id, cron_id, timed_out_counter, done, remaining
                FROM ir_cron_progress
                WHERE cron_id = %s
                ORDER BY id DESC
                LIMIT 1
            )
            SELECT *
            FROM ir_cron
            LEFT JOIN last_cron_progress lcp ON lcp.cron_id = ir_cron.id
            WHERE %s
            FOR NO KEY UPDATE SKIP LOCKED
        ",
        [SqlArg::Value(Value::Int(job_id)), SqlArg::Sql(where_clause)],
    )?;
    // Python executes the query here, lets TransactionRollbackError propagate
    // (another worker committed the new nextcall just before this query), and
    // reads the job with `cr.dictfetchone()`; a falsy job means "already
    // taken". The `FOR NO KEY UPDATE SKIP LOCKED` row lock needs a lock-aware
    // cursor, which the port's simple-query cursor does not implement yet.
    todo!(
        "TODO(port): ir_cron.py:311 needs PostgreSQL (FOR NO KEY UPDATE SKIP LOCKED \
         row locking; the port's cursor has no lock support yet)"
    );
}

// The worker functions of the Python file below would return the job as
// `Some(dict)` (with `done`/`remaining`/`timed_out_counter` defaulted to 0);
// see `acquire_one_job`.

method! {
    /// `_notify_admin(self, message)`: notify ``message`` to some administrator.
    ///
    /// The base implementation of this method does nothing. It is
    /// supposed to be overridden with some actual communication
    /// mechanism.
    async fn _notify_admin(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: String = p.get("message", String::new())?;
        p.done()?;
        log::warn!(target: TARGET, "{message}");
        Ok(Ret::None)
    }
}

/// `_process_job(cron_cr, job)`: execute the cron's server action in a
/// dedicated transaction (a Python `@classmethod`).
///
/// In case the previous process actually timed out, the cron's
/// server action is not executed and the cron is considered
/// `'failed'`.
///
/// The server action can use the progress API via the method
/// [`IrCron::_commit_progress`][`_commit_progress`] to report how many records
/// are done in each batch. Those progress notifications are used to determine
/// the job's [`CompletionStatus`] and to determine the next time the cron
/// will be executed:
///
/// - `'fully done'`: the cron is rescheduled later, it'll be executed again
///   after its regular time interval or upon a new trigger.
/// - `'partially done'`: the cron is rescheduled ASAP, it'll be executed
///   again by this or another cron worker once the other ready cron jobs have
///   been executed.
/// - `'failed'`: the cron is deactivated if it failed too many times over a
///   given time span; otherwise it is rescheduled later.
pub async fn process_job(
    registry: &Arc<Registry>,
    cron_cr: &Cursor,
    job: &mut Object,
) -> Result<(), OdooError> {
    let user_id = job_id_field(job, "user_id")?;
    let env = Environment::new(cron_cr.clone(), user_id, Object::new(), false, Arc::clone(registry))?;
    let ir_cron = env.model("ir.cron");

    ir_cron.call("_clear_schedule", &[Value::Object(job.clone())], &Object::new()).await?;
    let timed_out_counter = job.get("timed_out_counter").and_then(Value::as_i64).unwrap_or(0);
    let done = job.get("done").and_then(Value::as_i64).unwrap_or(0);
    let failed_by_timeout =
        timed_out_counter >= CONSECUTIVE_TIMEOUT_FOR_FAILURE && done == 0;

    let status = if !failed_by_timeout {
        run_job(registry, job).await?
    } else {
        let progress_id = job.get("progress_id").and_then(Value::as_i64);
        cron_cr
            .execute(
                "
                UPDATE ir_cron_progress
                SET timed_out_counter = 0
                WHERE id = %s
            ",
                &[progress_id.map(Value::Int).unwrap_or(null)],
            )
            .await?;
        let cron_name = job.get("cron_name").map(Value::to_string).unwrap_or_default();
        let job_id = job.get("id").map(Value::to_string).unwrap_or_default();
        log::error!(target: TARGET, "Job {cron_name:?} ({job_id}) timed out");
        CompletionStatus::Failed
    };

    // Python shares the `job` dict with `_run_job` (which may have set
    // `job['active'] = False`); the port snapshots it here, after the run.
    let job_value = Value::Object(job.clone());

    ir_cron
        .call(
            "_update_failure_count",
            &[job_value.clone(), Value::from(status.as_str())],
            &Object::new(),
        )
        .await?;

    if matches!(status, CompletionStatus::FullyDone | CompletionStatus::Failed) {
        ir_cron.call("_reschedule_later", &[job_value], &Object::new()).await?;
    } else if status == CompletionStatus::PartiallyDone {
        ir_cron.call("_reschedule_asap", &[job_value], &Object::new()).await?;
        if notify_cron_changes() {
            cron_cr.postcommit.add(notifydb_callback(env.clone())); // See: `_notifydb`
        }
    }
    // Python: `else: raise RuntimeError(f"unreachable {status=}")` -- the three
    // statuses above are exhaustive.
    Ok(())
}

/// The decision table of [`run_job`] -- Python:
///
/// ```text
/// match (success, done, remaining):
///     case (False, d, r) if d and r:  pass  (failed but committed progress)
///     case (False, _, _):             FAILED
///     case (True, _, 0):              FULLY_DONE (+ deactivate if requested)
///     case (True, 0, _) if loop == 0: PARTIALLY_DONE
///     case (True, 0, _):              PARTIALLY_DONE
///     case (True, _, _):              pass  (loop)
/// ```
///
/// Returns `(status, deactivate)`; `None` keeps the loop running.
fn run_loop_outcome(
    success: bool,
    done: i64,
    remaining: i64,
    loop_count: i64,
    progress_deactivate: bool,
) -> (Option<CompletionStatus>, bool) {
    match (success, done, remaining) {
        // The cron action failed but was nonetheless able
        // to commit some progress.
        // Hopefully this failure is temporary.
        (false, done, remaining) if done != 0 && remaining != 0 => (None, false),
        // The cron action failed, and was unable to commit
        // any progress this time. Consider it failed even
        // if it progressed in a previous loop iteration.
        (false, _, _) => (Some(CompletionStatus::Failed), false),
        // The cron action completed. Either it doesn't use
        // the progress API, either it reported no remaining
        // stuff to process.
        (true, _, 0) => (Some(CompletionStatus::FullyDone), progress_deactivate),
        // The cron action was able to determine there are
        // remaining records to process, but couldn't
        // process any of them.
        // Hopefully this condition is temporary.
        (true, 0, _) if loop_count == 0 => (Some(CompletionStatus::PartiallyDone), false),
        // The cron action was able to determine there are
        // remaining records to process, did process some
        // records in a previous loop iteration, but
        // processed none this time.
        (true, 0, _) => (Some(CompletionStatus::PartiallyDone), false),
        // The cron action was able to process some but not
        // all records. Loop.
        (true, _, _) => (None, false),
    }
}

/// `_run_job(job)`: execute the job's server action multiple times until it
/// completes. The completion status is returned (a Python `@classmethod`).
///
/// It is considered completed when either:
///
/// - the server action doesn't use the progress API, or returned
///   and notified that all records has been processed: `'fully done'`;
/// - the server action returned and notified that there are
///   remaining records to process, but this cron worker ran this
///   server action 10 times already: `'partially done'`;
/// - the server action was able to commit and notify some work done,
///   but later crashed due to an exception: `'partially done'`;
/// - the server action failed due to an exception and no progress
///   was notified: `'failed'`.
pub async fn run_job(registry: &Arc<Registry>, job: &mut Object) -> OdooResult<CompletionStatus> {
    let mut timed_out_counter = job.get("timed_out_counter").and_then(Value::as_i64).unwrap_or(0);

    let job_cr = registry.cursor(false).await?;
    let start_time = monotonic_secs();
    let user_id = job_id_field(job, "user_id")?;
    let job_id = job_id_field(job, "id")?;
    let cron_end_time = start_time + MIN_TIME_PER_JOB as f64;
    let env = Environment::new(
        job_cr.clone(),
        user_id,
        vals! {
            "lastcall": job.get("lastcall").cloned().unwrap_or(null),
            "cron_id": job_id,
            "cron_end_time": cron_end_time,
        },
        false,
        Arc::clone(registry),
    )?;
    let mut cron = env.model("ir.cron").browse(job_id);
    let cron_name = job.get("cron_name").map(Value::to_string).unwrap_or_default();
    let action_id = job_id_field(job, "ir_actions_server_id")?;

    let mut status: Option<CompletionStatus> = None;
    let mut loop_count: i64 = 0;
    let mut done: i64 = 0;
    let mut remaining: i64 = 0;
    log::info!(target: TARGET, "Job {cron_name:?} ({job_id}) starting");

    // stop after MIN_RUNS_PER_JOB runs and MIN_TIME_PER_JOB seconds, or
    // upon full completion or failure
    while status.is_none()
        && (loop_count < MIN_RUNS_PER_JOB || monotonic_secs() < cron_end_time)
    {
        // Python: cron, progress = cron._add_progress(timed_out_counter=...)
        // -- the port returns the progress recordset and injects the context
        // key here (see `_add_progress`, Deviations in the status file).
        let progress = ret_records(
            cron
                .call("_add_progress", &[Value::Int(timed_out_counter)], &Object::new())
                .await?,
            "_add_progress",
        )?;
        let progress_id = progress.id()?.to_value();
        cron = cron.with_context(vals! {"ir_cron_progress_id": progress_id});
        job_cr.commit().await?;

        // signaling check and commit is done inside `_callback`
        let success = match cron
            .call(
                "_callback",
                &[Value::from(cron_name.as_str()), Value::Int(action_id)],
                &Object::new(),
            )
            .await
        {
            Ok(_) => true,
            Err(e) => {
                log::error!(
                    target: TARGET,
                    "Job {cron_name:?} ({job_id}) server action #{action_id} failed: {e}",
                );
                false
            }
        };

        done = progress.get("done").await?.as_i64().unwrap_or(0);
        remaining = progress.get("remaining").await?.as_i64().unwrap_or(0);
        let progress_deactivate = progress.get("deactivate").await?.is_truthy();
        let (outcome, deactivate) =
            run_loop_outcome(success, done, remaining, loop_count, progress_deactivate);
        if let Some(outcome) = outcome {
            status = Some(outcome);
        }
        if deactivate {
            // Python: job['active'] = False -- the job dict is the job state the
            // reschedule step uses.
            if let Some(active) = job.get_mut("active") {
                *active = v!(false);
            }
        }
        if success && done == 0 && remaining != 0 && loop_count == 0 {
            log::warn!(target: TARGET, "Job {cron_name:?} ({job_id}) processed no record");
        }

        loop_count += 1;
        progress.set("timed_out_counter", 0).await?;
        timed_out_counter = 0;
        job_cr.commit().await?; // ensure we have no leftovers

        log::debug!(
            target: TARGET,
            "Job {cron_name:?} ({job_id}) processed {done} records, {remaining} records remaining",
        );
    }

    let status = status.unwrap_or(CompletionStatus::PartiallyDone);
    log::info!(
        target: TARGET,
        "Job {cron_name:?} ({job_id}) {status} (#loop {loop_count}; done {done}; remaining {remaining}; duration {:.2}s)",
        monotonic_secs() - start_time,
    );
    Ok(status)
}

/// The decision body of `_update_failure_count`: update cron ``failure_count``
/// and ``first_failure_date`` given the job's completion status. Deactivate
/// the cron when BOTH the counter reaches
/// [`MIN_FAILURE_COUNT_BEFORE_DEACTIVATION`] AND the time delta reaches
/// [`MIN_DELTA_BEFORE_DEACTIVATION`].
///
/// On `'fully done'` and `'partially done'`, the counter and
/// failure date are reset.
///
/// On `'failed'` the counter is increased and the first failure
/// date is set if the counter was 0. In case both thresholds are
/// reached, `active` is set to `False` and both values are
/// reset.
///
/// Returns `(failure_count, first_failure_date, active, admin_message)`.
fn compute_failure_update(
    now: NaiveDateTime,
    cron_name: &str,
    job_id: i64,
    failure_count: i64,
    first_failure_date: Option<NaiveDateTime>,
    active: bool,
    status: CompletionStatus,
) -> (i64, Option<NaiveDateTime>, bool, Option<String>) {
    let max_delta = MIN_DELTA_BEFORE_DEACTIVATION.to_chrono();
    if status != CompletionStatus::Failed {
        return (0, None, active, None);
    }
    let failure_count = failure_count + 1;
    let first_failure_date = first_failure_date.or(Some(now));
    let Some(first_failure_date) = first_failure_date else {
        // unreachable in Python too (`job['first_failure_date'] or now`)
        return (failure_count, None, active, None);
    };
    let notify = |message: String| -> (i64, Option<NaiveDateTime>, bool, Option<String>) {
        (failure_count, Some(first_failure_date), active, Some(message))
    };
    if failure_count >= MIN_FAILURE_COUNT_BEFORE_DEACTIVATION
        && first_failure_date + max_delta < now
    {
        return (
            0,
            None,
            false,
            // Python formats the message with `repr(job['cron_name'])`
            Some(format!(
                "Cron job '{cron_name}' ({job_id}) has been deactivated after failing \
                 {MIN_FAILURE_COUNT_BEFORE_DEACTIVATION} times. \
                 More information can be found in the server logs around {now}."
            )),
        );
    }
    let count_str = failure_count.to_string();
    if (first_failure_date + max_delta < now
        && MIN_FAILURE_COUNT_BEFORE_DEACTIVATION / 2
            <= failure_count
            && failure_count <= MIN_FAILURE_COUNT_BEFORE_DEACTIVATION)
        || (failure_count > MIN_FAILURE_COUNT_BEFORE_DEACTIVATION
            && first_failure_date + max_delta / 2 < now
            // throttle: number with 1 digit followed only by 0's
            && count_str.trim_end_matches('0').len() == 1)
    {
        return notify(format!(
            "Cron job '{cron_name}' ({job_id}) is failing and will be deactivated if you \
             don't take action. \
             More information can be found in the server logs around {now}."
        ));
    }
    (failure_count, Some(first_failure_date), active, None)
}

method! {
    /// `@api.model def _update_failure_count(self, job, status)`.
    async fn _update_failure_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let job: Object = p.get("job", Object::new())?;
        let status: String = p.get("status", String::new())?;
        p.done()?;
        let status = CompletionStatus::from_status_str(&status)?;
        let now = truncate_micros(recs.env().cr().now().await?);
        let cron_name = job.get("cron_name").and_then(Value::as_str).unwrap_or("").to_string();
        let job_id = job_id_field(&job, "id")?;
        let (failure_count, first_failure_date, active, admin_message) = compute_failure_update(
            now,
            &cron_name,
            job_id,
            job.get("failure_count").and_then(Value::as_i64).unwrap_or(0),
            datetime_to_datetime(job.get("first_failure_date").unwrap_or(&null))?,
            job.get("active").map(Value::is_truthy).unwrap_or(false),
            status,
        );
        if let Some(message) = admin_message {
            recs.call("_notify_admin", &[v!(message)], &Object::new()).await?;
        }
        recs.env()
            .cr()
            .execute(
                "
            UPDATE ir_cron
            SET failure_count = %s,
                first_failure_date = %s,
                active = %s
            WHERE id = %s
        ",
                &[
                    Value::Int(failure_count),
                    first_failure_date.map(Value::Datetime).unwrap_or(null),
                    Value::Bool(active),
                    Value::Int(job_id),
                ],
            )
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `@api.model def _clear_schedule(self, job)`: remove triggers for the
    /// given job.
    async fn _clear_schedule(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let job: Object = p.get("job", Object::new())?;
        p.done()?;
        let now = truncate_micros(recs.env().cr().now().await?);
        let job_id = job_id_field(&job, "id")?;
        recs.env()
            .cr()
            .execute(
                "
            DELETE FROM ir_cron_trigger
            WHERE cron_id = %s
              AND call_at <= %s
        ",
                &[Value::Int(job_id), Value::Datetime(now)],
            )
            .await?;
        Ok(Ret::None)
    }
}

/// The nextcall computation of `_reschedule_later`, as a pure function.
///
/// Python:
///
/// ```text
/// while nextcall <= now:
///     nextcall = fields.Datetime.context_timestamp(self, nextcall)
///     nextcall += interval
///     nextcall = nextcall.astimezone(timezone.utc).replace(tzinfo=None)
/// ```
///
/// The interval is added in the user timezone (the hour stays the same across
/// DST changes); a local time landing in a DST gap maps back to UTC with the
/// pre-transition offset, like Python's `astimezone` with `fold=0`.
fn reschedule_next_call(
    now: NaiveDateTime,
    mut nextcall: NaiveDateTime,
    interval: RelativeDelta,
    tz: Tz,
) -> OdooResult<NaiveDateTime> {
    while nextcall <= now {
        // fields.Datetime.context_timestamp: naive UTC -> aware local
        let local = tz.from_utc_datetime(&nextcall);
        let Some(wall) = local.naive_local().add_relative(interval.clone()) else {
            return Err(OdooError::internal("interval addition overflowed"));
        };
        // astimezone(utc).replace(tzinfo=None) with Python's fold=0 semantics
        let Some(offset) = tz.offset_from_local_datetime(&wall).earliest() else {
            return Err(OdooError::internal("unresolvable local time after the interval addition"));
        };
        nextcall = wall - offset.fix();
    }
    Ok(nextcall)
}

method! {
    /// `@api.model def _reschedule_later(self, job)`: reschedule the job to be
    /// executed later, after its regular interval or upon a trigger.
    async fn _reschedule_later(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let job: Object = p.get("job", Object::new())?;
        p.done()?;
        let now = truncate_micros(recs.env().cr().now().await?);
        let nextcall = datetime_to_datetime(job.get("nextcall").unwrap_or(&null))?
            .ok_or_else(|| OdooError::internal("job has no nextcall"))?;
        // Use the timezone of the user when adding the interval. When adding a
        // day or more, the user may want to keep the same hour each day.
        // The interval won't be fixed, but the hour will stay the same,
        // even when changing DST.
        let interval_type = job.get("interval_type").and_then(Value::as_str).unwrap_or("");
        let interval_number = job.get("interval_number").and_then(Value::as_i64).unwrap_or(1);
        let interval = interval_delta(interval_type, interval_number)?;
        let tz = match recs.env().context().get("tz").and_then(Value::as_str) {
            Some(tz) => tz.parse().unwrap_or(chrono_tz::UTC),
            None => recs.env().tz_of_record().await,
        };
        let nextcall = reschedule_next_call(now, nextcall, interval, tz)?;
        let job_id = job_id_field(&job, "id")?;
        recs.env()
            .cr()
            .execute(
                "
            UPDATE ir_cron
            SET nextcall = %s,
                lastcall = %s
            WHERE id = %s
        ",
                &[Value::Datetime(nextcall), Value::Datetime(now), Value::Int(job_id)],
            )
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `@api.model def _reschedule_asap(self, job)`: reschedule the job to be
    /// executed ASAP, after the other cron jobs had a chance to run.
    async fn _reschedule_asap(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let job: Object = p.get("job", Object::new())?;
        p.done()?;
        let now = truncate_micros(recs.env().cr().now().await?);
        let job_id = job_id_field(&job, "id")?;
        recs.env()
            .cr()
            .execute(
                "
            INSERT INTO ir_cron_trigger(call_at, cron_id)
            VALUES (%s, %s)
        ",
                &[Value::Datetime(now), Value::Int(job_id)],
            )
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_callback(self, cron_name, server_action_id)`: run the method
    /// associated to a given job. It takes care of logging
    /// and exception handling. Note that the user running the server action
    /// is the user calling this method.
    async fn _callback(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let cron_name: String = p.get("cron_name", String::new())?;
        let server_action_id: i64 = p.get("server_action_id", 0)?;
        p.done()?;
        recs.ensure_one()?;
        let env = recs.env();
        log::debug!(
            target: TARGET,
            "cron.object.execute({:?}, {}, '*', {:?}, {})",
            env.cr().dbname(),
            env.uid(),
            cron_name,
            server_action_id,
        );
        match recs
            .model("ir.actions.server")
            .browse(server_action_id)
            .call("run", &[], &Object::new())
            .await
        {
            Ok(_) => {
                env.flush_all().await?;
                env.cr().commit().await?;
                Ok(Ret::None)
            }
            Err(e) => {
                env.cr().rollback().await?;
                Err(e)
            }
        }
    }
}

method! {
    /// `write(self, vals)`.
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if let Err(e) = recs.lock_for_update(true).await {
            if matches!(e, OdooError::LockError(_)) {
                return Err(OdooError::user(
                    "Record cannot be modified right now: \
                     This cron task is currently being executed and may not be modified \
                     Please try again in a few minutes",
                ));
            }
            return Err(e);
        }
        if (vals.contains_key("nextcall") || vals.get("active").map(Value::is_truthy).unwrap_or(false))
            && notify_cron_changes()
        {
            recs.env().cr().postcommit.add(notifydb_callback(recs.env().clone()));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `@api.ondelete(at_uninstall=False) def _unlink_unless_running(self)`.
    async fn _unlink_unless_running(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        if let Err(e) = recs.lock_for_update(false).await {
            if matches!(e, OdooError::LockError(_)) {
                return Err(OdooError::user(
                    "Record cannot be modified right now: \
                     This cron task is currently being executed and may not be modified \
                     Please try again in a few minutes",
                ));
            }
            return Err(e);
        }
        Ok(Ret::None)
    }
}

method! {
    /// `@api.model def toggle(self, model, domain)`.
    async fn toggle(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let domain: Value = p.get("domain", v!([]))?;
        p.done()?;
        // Prevent deactivated cron jobs from being re-enabled through side effects on
        // neutralized databases.
        let neutralized = ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_bool", &[v!("database.is_neutralized")], &Object::new())
                .await?,
            "ir.config_parameter.get_bool",
        )?;
        if neutralized.is_truthy() {
            return Ok(Ret::Value(v!(true)));
        }

        let active = recs.env().model(&model).search_count(&domain, None).await? > 0;
        if let Err(e) = recs.lock_for_update(true).await {
            if matches!(e, OdooError::LockError(_)) {
                return Ok(Ret::Value(v!(true)));
            }
            return Err(e);
        }
        recs.write(vals! {"active": active}).await?;
        Ok(Ret::None)
    }
}

/// The `coalesce` math of `_trigger`: every trigger is shifted to the end of
/// the coalescing window (`datetime.fromtimestamp(math.ceil(dt.timestamp() /
/// factor) * factor)`).
///
/// DEVIATION: Python's naive `datetime.timestamp()` rounds in *local* time;
/// the port rounds in UTC. The rounding boundaries are identical for every
/// timezone whose offset from UTC is a whole number of minutes, which covers
/// every real timezone.
fn coalesce_at_list(at_list: Vec<NaiveDateTime>, coalesce: i64) -> Vec<NaiveDateTime> {
    if coalesce == 0 {
        return at_list;
    }
    let factor = (coalesce * 60) as f64;
    at_list
        .into_iter()
        .map(|dt| {
            let timestamp = dt.and_utc().timestamp() as f64;
            let rounded = (timestamp / factor).ceil() * factor;
            chrono::DateTime::from_timestamp(rounded as i64, 0)
                .expect("rounded timestamp is in range")
                .naive_utc()
        })
        .collect()
}

method! {
    /// `_trigger(self, at=None, *, coalesce=0)`: schedule a cron job to be
    /// executed soon independently of its ``nextcall`` field value.
    ///
    /// By default, the cron is scheduled to be executed the next time
    /// the cron worker wakes up, but the optional `at` argument may be
    /// given to delay the execution later, with a precision down to 1
    /// minute.
    ///
    /// The method may be called with a datetime or an iterable of
    /// datetime. The actual implementation is in :meth:`~._trigger_list`,
    /// which is the recommended method for overrides.
    ///
    /// :param at:
    ///     When to execute the cron, at one or several moments in time
    ///     instead of as soon as possible.
    /// :param coalesce: coalescing window, in minutes, every trigger
    ///     is shifted to the end of the window, this allows limiting
    ///     the number or frequency of wakeups for less pressing triggers
    /// :return: the created triggers records
    async fn _trigger(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let at: Option<Value> = p.opt("at")?;
        let coalesce: i64 = p.get("coalesce", 0)?;
        p.done()?;
        // Python: None -> [fields.Datetime.now()]; datetime -> [at];
        // iterable -> list(at)
        let at_list: Vec<NaiveDateTime> = match at {
            None => vec![datetime_now()],
            Some(Value::Array(items)) | Some(Value::Tuple(items)) => {
                let mut at_list = Vec::with_capacity(items.len());
                for item in &items {
                    match datetime_to_datetime(item)? {
                        Some(at) => at_list.push(at),
                        None => {
                            return Err(OdooError::internal(
                                "at expects datetimes (Python: assert isinstance(at, datetime))",
                            ));
                        }
                    }
                }
                at_list
            }
            Some(at) => {
                vec![datetime_to_datetime(&at)?
                    .ok_or_else(|| OdooError::internal("at expects a datetime"))?]
            }
        };
        let at_list = coalesce_at_list(at_list, coalesce);
        let at_list = Value::Array(at_list.into_iter().map(Value::Datetime).collect());
        recs.call("_trigger_list", &[at_list], &Object::new()).await
    }
}

method! {
    /// `_trigger_list(self, at_list)`: implementation of :meth:`~._trigger`.
    ///
    /// :param at_list: Execute the cron later, at precise moments in time.
    /// :return: the created triggers records
    async fn _trigger_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let at_values: Vec<Value> = p.get("at_list", Vec::new())?;
        p.done()?;
        recs.ensure_one()?;
        let mut at_list: Vec<NaiveDateTime> = Vec::with_capacity(at_values.len());
        for value in &at_values {
            match datetime_to_datetime(value)? {
                Some(at) => at_list.push(at),
                None => return Err(OdooError::internal("at_list expects datetimes")),
            }
        }
        let now = datetime_now();

        if !recs.sudo(true).get("active").await?.is_truthy() {
            // skip triggers that would be ignored
            at_list.retain(|at| *at > now);
        }

        if at_list.is_empty() {
            return Ok(Ret::Records(recs.model("ir.cron.trigger")));
        }

        let cron_id = recs.id()?.as_i64().ok_or_else(|| {
            OdooError::internal("_trigger_list requires a database record")
        })?;
        let trigger_values: Vec<Object> = at_list
            .iter()
            .map(|at| vals! {"cron_id": cron_id, "call_at": Value::Datetime(*at)})
            .collect();
        let triggers = recs
            .model("ir.cron.trigger")
            .sudo(true)
            .create(trigger_values)
            .await?;
        {
            // Python: `if _logger.isEnabledFor(logging.DEBUG)` -- the log crate
            // checks the level itself
            let ats = at_list
                .iter()
                .map(|at| at.format("%Y-%m-%d %H:%M:%S").to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let name = recs.sudo(true).get("name").await?.to_string();
            log::debug!(target: TARGET, "Job {name:?} ({cron_id}) will execute at {ats}");
        }

        if at_list.iter().min().map_or(false, |min_at| *min_at <= now) || notify_cron_changes() {
            recs.env().cr().postcommit.add(notifydb_callback(recs.env().clone()));
        }
        Ok(Ret::Records(triggers))
    }
}

method! {
    /// `@api.model def _notifydb(self)`: wake up the cron workers.
    ///
    /// The ODOO_NOTIFY_CRON_CHANGES environment variable allows to force the
    /// notifydb on both IrCron modification and on trigger creation (regardless
    /// of call_at)
    async fn _notifydb(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let dbname = recs.env().cr().dbname().to_string();
        let db_system = config::config().get("db_system").as_str().unwrap_or("").to_string();
        let connection = sql_db::db_connect(&db_system, false, false)?;
        let cr = connection.cursor(Some(false)).await?;
        let query = SQL::format(
            "SELECT %s('cron_trigger', %s)",
            [
                SqlArg::Sql(SQL::identifier(&odoo_notify_function())?),
                SqlArg::Value(Value::from(dbname)),
            ],
        )?;
        cr.execute_sql(&query).await?;
        log::debug!(target: TARGET, "cron workers notified");
        Ok(Ret::None)
    }
}

method! {
    /// `_add_progress(self, *, timed_out_counter=None)`: create a progress
    /// record for the given cron and add it to its context.
    ///
    /// :param int timed_out_counter: the number of times the cron has
    ///     consecutively timed out
    /// :return: a pair ``(cron, progress)``, where the progress has
    ///     been injected inside the cron's context
    ///
    /// DEVIATION: the port returns the progress recordset only; the caller
    /// ([`run_job`]) injects `ir_cron_progress_id` into the context (a `Ret`
    /// cannot carry two recordsets).
    async fn _add_progress(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let timed_out_counter: Option<i64> = p.opt("timed_out_counter")?;
        p.done()?;
        let cron_id = recs.id()?.as_i64().ok_or_else(|| {
            OdooError::internal("_add_progress requires a database record")
        })?;
        let progress = recs
            .model("ir.cron.progress")
            .sudo(true)
            .create(vec![vals! {
                "cron_id": cron_id,
                "remaining": 0,
                "done": 0,
                // we use timed_out_counter + 1 so that if the current execution
                // times out, the counter already takes it into account
                "timed_out_counter": timed_out_counter.map(|n| n + 1).unwrap_or(0),
            }])
            .await?;
        Ok(Ret::Records(progress))
    }
}

method! {
    /// Python: decorated with `@deprecated("Since 19.0, use _commit_progress")`
    /// (the deprecation warning machinery is Python-specific and not ported).
    ///
    /// `_notify_progress(self, *, done, remaining, deactivate=False)`: log the
    /// progress of the cron job.
    /// Use ``_commit_progress()`` instead.
    ///
    /// :param int done: the number of tasks already processed
    /// :param int remaining: the number of tasks left to process
    /// :param bool deactivate: whether the cron will be deactivated
    async fn _notify_progress(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let done: i64 = p.get("done", 0)?;
        let remaining: i64 = p.get("remaining", 0)?;
        let deactivate: bool = p.get("deactivate", false)?;
        p.done()?;
        let Some(progress_id) = recs.env().context().get("ir_cron_progress_id").cloned() else {
            return Ok(Ret::None);
        };
        if done < 0 || remaining < 0 {
            return Err(OdooError::internal("`done` and `remaining` must be positive integers."));
        }
        let progress_id = progress_id.as_i64().unwrap_or(0);
        let progress = recs.model("ir.cron.progress").sudo(true).browse(progress_id);
        // Python: assert progress.cron_id.id == self.env.context.get('cron_id')
        let progress_cron_id = progress.recs("cron_id").await?.id().ok().and_then(|id| id.as_i64());
        let context_cron_id = recs.env().context().get("cron_id").and_then(Value::as_i64);
        if progress_cron_id != context_cron_id {
            return Err(OdooError::internal("Progress on the wrong cron_id"));
        }
        progress
            .write(vals! {
                "remaining": remaining,
                "done": done,
                "deactivate": deactivate,
            })
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `@api.model def _commit_progress(self, processed=0, *, remaining=None,
    /// deactivate=False) -> float`: commit and log progress for the batch from
    /// a cron function.
    ///
    /// The number of items processed is added to the current done count.
    /// If you don't specify a remaining count, the number of items processed
    /// is subtracted from the existing remaining count.
    ///
    /// If called from outside the cron job, the progress function call will
    /// just commit.
    ///
    /// :param processed: number of processed items in this step
    /// :param remaining: set the remaining count to the given count
    /// :param deactivate: deactivate the cron after running it
    /// :return: remaining time (seconds) for the cron run
    async fn _commit_progress(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let processed: i64 = p.get("processed", 0)?;
        let remaining: Option<i64> = p.opt("remaining")?;
        let deactivate: bool = p.get("deactivate", false)?;
        p.done()?;
        let ctx = recs.env().context();
        let progress_id = ctx.get("ir_cron_progress_id").and_then(Value::as_i64);
        let progress = recs
            .model("ir.cron.progress")
            .sudo(true)
            .browse(progress_id.unwrap_or_default());
        if progress.is_empty() {
            // not called during a cron, just commit
            recs.env().cr().commit().await?;
            return Ok(Ret::Value(v!(f64::INFINITY)));
        }
        if processed < 0 {
            return Err(OdooError::internal("processed must be positive"));
        }
        if remaining.unwrap_or(0) < 0 {
            return Err(OdooError::internal("remaining must be positive"));
        }
        // Python: assert progress.cron_id.id == ctx.get('cron_id')
        let progress_cron_id = progress.recs("cron_id").await?.id().ok().and_then(|id| id.as_i64());
        let context_cron_id = ctx.get("cron_id").and_then(Value::as_i64);
        if progress_cron_id != context_cron_id {
            return Err(OdooError::internal("Progress on the wrong cron_id"));
        }
        let remaining = match remaining {
            Some(remaining) => remaining,
            None => (progress.get("remaining").await?.as_i64().unwrap_or(0) - processed).max(0),
        };
        let done = progress.get("done").await?.as_i64().unwrap_or(0) + processed;
        let mut vals = vals! {
            "remaining": remaining,
            "done": done,
        };
        if deactivate {
            vals.insert("deactivate".to_string(), v!(true));
        }
        progress.write(vals).await?;
        recs.env().cr().commit().await?;
        let cron_end_time = ctx.get("cron_end_time").and_then(Value::to_f64).unwrap_or(f64::INFINITY);
        Ok(Ret::Value(Value::from((cron_end_time - monotonic_secs()).max(0.0))))
    }
}

method! {
    /// `@api.model def _rollback_progress(self)`: the rollback with the same
    /// logic as the commit for cron jobs.
    async fn _rollback_progress(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.env().cr().rollback().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_open_parent_action(self)`.
    async fn action_open_parent_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = args;
        recs.recs("ir_actions_server_id").await?.call("action_open_parent_action", &[], kwargs).await
    }
}

method! {
    /// `action_open_scheduled_action(self)`.
    async fn action_open_scheduled_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = args;
        recs.recs("ir_actions_server_id").await?.call("action_open_scheduled_action", &[], kwargs).await
    }
}

method! {
    /// `default=lambda self: self.env.user` of `user_id`.
    async fn _default_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        Ok(Ret::Value(recs.env().user().id()?.to_value()))
    }
}

method! {
    /// `default=fields.Datetime.now` of `nextcall`.
    async fn _default_nextcall(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Ok(Ret::Value(Value::Datetime(datetime_now())))
    }
}

/// `IrCronTrigger` (`models.Model`).
pub struct IrCronTrigger;

impl ModelDef for IrCronTrigger {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.cron.trigger") // _name
            .description("Triggered Action") // _description
            .rec_name("cron_id") // _rec_name
            .allow_sudo_commands(false) // _allow_sudo_commands = False
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("cron_id", "ir.cron").index(true).required(true).ondelete("cascade"),
            FieldDef::datetime("call_at").index(true).required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_gc_cron_triggers", _gc_cron_triggers).autovacuum(true)]
    }
}

method! {
    /// `@api.autovacuum def _gc_cron_triggers(self)`: active cron jobs are
    /// cleared by `_clear_schedule` when the job starts.
    async fn _gc_cron_triggers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        // Python: datetime.now() + relativedelta(weeks=-1)
        let cutoff = Local::now()
            .naive_local()
            .add_relative(RelativeDelta::weeks(-1))
            .ok_or_else(|| OdooError::internal("datetime subtraction overflowed"))?;
        let domain = v!([
            v!(["call_at", "<", Value::Datetime(cutoff)]),
            v!(["cron_id.active", "=", false]),
        ]);
        let records = recs.search(&domain, 0, Some(GC_UNLINK_LIMIT), Some("")).await?;
        records.unlink().await?;
        Ok(Ret::Value(v!([records.len() as i64, records.len() as i64 == GC_UNLINK_LIMIT])))
        // done, remaining
    }
}

/// `IrCronProgress` (`models.Model`).
pub struct IrCronProgress;

impl ModelDef for IrCronProgress {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.cron.progress") // _name
            .description("Progress of Scheduled Action") // _description
            .rec_name("cron_id") // _rec_name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("cron_id", "ir.cron").required(true).index(true).ondelete("cascade"),
            FieldDef::integer("remaining").default(v!(0)),
            FieldDef::integer("done").default(v!(0)),
            FieldDef::boolean("deactivate"),
            FieldDef::integer("timed_out_counter").default(v!(0)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_gc_cron_progress", _gc_cron_progress).autovacuum(true)]
    }
}

method! {
    /// `@api.autovacuum def _gc_cron_progress(self)`.
    async fn _gc_cron_progress(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        // Python: datetime.now() - relativedelta(weeks=1)
        let cutoff = Local::now()
            .naive_local()
            .sub_relative(RelativeDelta::weeks(1))
            .ok_or_else(|| OdooError::internal("datetime subtraction overflowed"))?;
        let domain = v!([v!(["create_date", "<", Value::Datetime(cutoff)])]);
        let records = recs.search(&domain, 0, Some(GC_UNLINK_LIMIT), Some("")).await?;
        records.unlink().await?;
        Ok(Ret::Value(v!([records.len() as i64, records.len() as i64 == GC_UNLINK_LIMIT])))
        // done, remaining
    }
}

/// The classes of this unit file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrCron), Arc::new(IrCronTrigger), Arc::new(IrCronProgress)]
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass};

    /// A registry with the composed `ir.cron` class of this unit (fields and
    /// method chains installed) and a minimal `res.users`, on a null-cursor
    /// environment: every statement succeeds and selects nothing, so the
    /// worker functions and the write-lock path run without a database.
    fn test_env() -> Environment {
        let mut registry = Registry::init("unit_base_ir_cron", Vec::new());
        for (def_name, def_meta, def_fields, def_methods) in [
            (
                "ir.cron",
                IrCron.meta(),
                IrCron.fields(),
                IrCron.methods(),
            ),
            (
                "ir.cron.trigger",
                IrCronTrigger.meta(),
                IrCronTrigger.fields(),
                IrCronTrigger.methods(),
            ),
            (
                "ir.cron.progress",
                IrCronProgress.meta(),
                IrCronProgress.fields(),
                IrCronProgress.methods(),
            ),
        ] {
            let mut class = ModelClass::new(def_name, def_meta);
            for field in def_fields {
                class.fields.insert(field.name.clone(), field);
            }
            let mut order: Vec<&'static str> = Vec::new();
            let mut grouped: std::collections::HashMap<&'static str, Vec<Method>> =
                std::collections::HashMap::new();
            for method in def_methods {
                let chain = grouped.entry(method.name).or_insert_with(|| {
                    order.push(method.name);
                    Vec::new()
                });
                chain.push(method);
            }
            for name in order {
                let methods = grouped.remove(name).expect("grouped methods");
                class
                    .methods
                    .insert(name.to_string(), Arc::new(MethodChain::from_methods(methods)));
            }
            registry.set_model(def_name, Arc::new(class));
        }
        // res.users: `tz_of_record` reads the scheduler user's timezone
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".to_string(), FieldDef::id());
        users.fields.insert("tz".to_string(), FieldDef::char("tz"));
        registry.set_model("res.users", Arc::new(users));
        Environment::null_cursor(Arc::new(registry))
    }

    #[test]
    fn test_completion_status_values() {
        // Python: CompletionStatus is a StrEnum
        assert_eq!(CompletionStatus::FullyDone.as_str(), "fully done");
        assert_eq!(CompletionStatus::PartiallyDone.as_str(), "partially done");
        assert_eq!(CompletionStatus::Failed.as_str(), "failed");
        assert_eq!(CompletionStatus::Failed.to_string(), "failed");
        assert_eq!(
            CompletionStatus::from_status_str("fully done").expect("status"),
            CompletionStatus::FullyDone,
        );
        assert!(CompletionStatus::from_status_str("nope").is_err());
    }

    #[test]
    fn test_interval_delta() {
        // _intervalTypes, including `'weeks': relativedelta(days=7 * interval)`
        assert_eq!(interval_delta("days", 2).expect("days"), RelativeDelta::days(2));
        assert_eq!(interval_delta("hours", 3).expect("hours"), RelativeDelta::hours(3));
        assert_eq!(interval_delta("weeks", 2).expect("weeks"), RelativeDelta::days(14));
        assert_eq!(interval_delta("months", 1).expect("months"), RelativeDelta::months(1));
        assert_eq!(interval_delta("minutes", 30).expect("minutes"), RelativeDelta::minutes(30));
        assert!(interval_delta("centuries", 1).is_err());
    }

    // Expectations computed with `dateutil.relativedelta`, like the Python
    // loop of `_reschedule_later` (`while nextcall <= now: nextcall =
    // context_timestamp(nextcall) + interval; nextcall = astimezone(utc)`).
    #[test]
    fn test_reschedule_next_call() {
        let dt = |y, m, d, h, mi| NaiveDateTime::parse_from_str(&format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}"), "%Y-%m-%d %H:%M").expect("datetime");
        let utc = chrono_tz::UTC;
        let brussels: Tz = "Europe/Brussels".parse().expect("timezone");

        // a future nextcall is left untouched
        assert_eq!(
            reschedule_next_call(dt(2026, 1, 1, 10, 0), dt(2026, 1, 2, 9, 0), interval_delta("days", 1).unwrap(), utc)
                .expect("nextcall"),
            dt(2026, 1, 2, 9, 0),
        );
        // overdue by 5.5h with a 2h interval: 10:00 -> 12:00 -> 14:00 -> 16:00
        assert_eq!(
            reschedule_next_call(dt(2026, 1, 1, 15, 30), dt(2026, 1, 1, 10, 0), interval_delta("hours", 2).unwrap(), utc)
                .expect("nextcall"),
            dt(2026, 1, 1, 16, 0),
        );
        // months clamp the day like relativedelta: 01-31 -> 02-28 -> 03-28
        assert_eq!(
            reschedule_next_call(dt(2026, 3, 1, 0, 0), dt(2026, 1, 31, 12, 0), interval_delta("months", 1).unwrap(), utc)
                .expect("nextcall"),
            dt(2026, 3, 28, 12, 0),
        );
        // 2025-12-31 + 2 months clamps to 2026-02-28
        assert_eq!(
            reschedule_next_call(dt(2026, 1, 1, 12, 0), dt(2025, 12, 31, 12, 0), interval_delta("months", 2).unwrap(), utc)
                .expect("nextcall"),
            dt(2026, 2, 28, 12, 0),
        );
        // weeks are days * 7
        assert_eq!(
            reschedule_next_call(dt(2026, 1, 8, 0, 0), dt(2026, 1, 1, 23, 30), interval_delta("weeks", 1).unwrap(), utc)
                .expect("nextcall"),
            dt(2026, 1, 8, 23, 30),
        );
        // equal to now counts as overdue: 10:32 + 5 minutes
        assert_eq!(
            reschedule_next_call(dt(2026, 1, 1, 10, 32), dt(2026, 1, 1, 10, 32), interval_delta("minutes", 5).unwrap(), utc)
                .expect("nextcall"),
            dt(2026, 1, 1, 10, 37),
        );
        // the same math holds with a non-UTC user timezone (constant offset):
        // 22:00 UTC = 23:00 local; the loop converges to 00:00 UTC on Jan 2
        assert_eq!(
            reschedule_next_call(dt(2026, 1, 1, 23, 30), dt(2026, 1, 1, 22, 0), interval_delta("hours", 1).unwrap(), brussels)
                .expect("nextcall"),
            dt(2026, 1, 2, 0, 0),
        );
    }

    // Port of `TestIrCronTriggerCoalescing` (frozen at 1999-09-30 10:32, a
    // COALESCE_WINDOW_MINS of 5): every trigger is shifted to the end of the
    // coalescing window.
    #[test]
    fn test_trigger_coalesce() {
        let dt = |h, m| NaiveDateTime::parse_from_str(&format!("1999-09-30 {h:02}:{m:02}"), "%Y-%m-%d %H:%M").expect("datetime");
        let coalesce = 5; // COALESCE_WINDOW_MINS

        // test_cron_trigger_coalesce_instant: `_trigger(coalesce=5)` from now
        assert_eq!(coalesce_at_list(vec![dt(10, 32)], coalesce), vec![dt(10, 35)]);
        // test_cron_trigger_coalesce_explicit: now + 11 minutes
        assert_eq!(coalesce_at_list(vec![dt(10, 43)], coalesce), vec![dt(10, 45)]);
        // test_cron_trigger_coalesce_same_window: both fall on the same end
        assert_eq!(
            coalesce_at_list(vec![dt(10, 33), dt(10, 34)], coalesce),
            vec![dt(10, 35), dt(10, 35)],
        );
        // test_cron_trigger_coalesce_different_windows
        assert_eq!(
            coalesce_at_list(vec![dt(10, 34), dt(10, 36)], coalesce),
            vec![dt(10, 35), dt(10, 40)],
        );
        // coalesce=0 is a no-op
        assert_eq!(coalesce_at_list(vec![dt(10, 32)], 0), vec![dt(10, 32)]);
    }

    // The `match (success, done, remaining)` of `_run_job`.
    #[test]
    fn test_run_loop_outcome() {
        // (False, d, r) if d and r: failed but committed progress -- keep looping
        assert_eq!(run_loop_outcome(false, 2, 3, 0, false), (None, false));
        // (False, _, _): failed without progress this time
        assert_eq!(run_loop_outcome(false, 0, 0, 0, false), (Some(CompletionStatus::Failed), false));
        assert_eq!(run_loop_outcome(false, 0, 5, 1, false), (Some(CompletionStatus::Failed), false));
        // (True, _, 0): fully done, and the progress may deactivate the cron
        assert_eq!(run_loop_outcome(true, 4, 0, 0, false), (Some(CompletionStatus::FullyDone), false));
        assert_eq!(run_loop_outcome(true, 0, 0, 3, true), (Some(CompletionStatus::FullyDone), true));
        // (True, 0, _) if loop_count == 0: remaining but nothing processed
        assert_eq!(run_loop_outcome(true, 0, 3, 0, false), (Some(CompletionStatus::PartiallyDone), false));
        // (True, 0, _): nothing processed in this iteration
        assert_eq!(run_loop_outcome(true, 0, 3, 1, false), (Some(CompletionStatus::PartiallyDone), false));
        // (True, _, _): some processed, loop again
        assert_eq!(run_loop_outcome(true, 2, 3, 1, false), (None, false));
    }

    // The threshold logic of `_update_failure_count` (deactivate when BOTH
    // MIN_FAILURE_COUNT_BEFORE_DEACTIVATION and MIN_DELTA_BEFORE_DEACTIVATION
    // are reached).
    #[test]
    fn test_compute_failure_update() {
        let now = NaiveDateTime::parse_from_str("2026-03-01 12:00:00", "%Y-%m-%d %H:%M:%S").expect("datetime");
        let days_ago = |days: i64| now - chrono::Duration::days(days);

        // fully done / partially done reset the counters
        assert_eq!(
            compute_failure_update(now, "job", 1, 4, Some(days_ago(8)), true, CompletionStatus::FullyDone),
            (0, None, true, None),
        );

        // a first failure only counts it
        let (count, first, active, message) =
            compute_failure_update(now, "job", 1, 0, None, true, CompletionStatus::Failed);
        assert_eq!((count, first.is_some(), active, message.is_none()), (1, true, true, true));

        // failing 5 times within the week: count increases, no message yet
        let (count, first, active, message) =
            compute_failure_update(now, "job", 1, 3, Some(days_ago(1)), true, CompletionStatus::Failed);
        assert_eq!((count, active, message.is_none()), (4, true, true));
        assert_eq!(first, Some(days_ago(1)));

        // 5 failures and the first failure is older than 7 days: deactivated
        let (count, first, active, message) =
            compute_failure_update(now, "job", 1, 4, Some(days_ago(8)), true, CompletionStatus::Failed);
        assert_eq!((count, first, active), (0, None, false));
        let message = message.expect("deactivation message");
        assert!(message.contains("has been deactivated"), "{message}");
        assert!(message.contains("'job'"), "{message}");

        // between 3 and 5 failures, past the week: warning without deactivation
        let (_, _, active, message) =
            compute_failure_update(now, "job", 1, 3, Some(days_ago(8)), true, CompletionStatus::Failed);
        assert!(active);
        let message = message.expect("warning message");
        assert!(message.contains("is failing"), "{message}");

        // more than 5 failures past half the week, throttled (1 digit + 0s)
        let (_, _, _, message) =
            compute_failure_update(now, "job", 1, 999, Some(days_ago(4)), true, CompletionStatus::Failed);
        // 1000 -> strip('0') == "1": throttled warning
        assert!(message.is_some());

        // ...but a non-round count is not reported
        let (_, _, _, message) =
            compute_failure_update(now, "job", 1, 998, Some(days_ago(4)), true, CompletionStatus::Failed);
        assert!(message.is_none());

        // less than half the week: no report even above the count
        let (_, _, _, message) =
            compute_failure_update(now, "job", 1, 999, Some(days_ago(1)), true, CompletionStatus::Failed);
        assert!(message.is_none());
    }

    // `_check_version` on a null cursor: no row means BadModuleState.
    #[tokio::test]
    async fn test_check_version_bad_module_state() {
        let cr = Cursor::null("unit_base_ir_cron");
        let result = check_version(&cr).await;
        assert_eq!(result.expect_err("no ir_module_module row"), ProcessError::BadModuleState);
    }

    #[tokio::test]
    async fn test_get_ready_sql_condition() {
        let cr = Cursor::null("unit_base_ir_cron");
        let condition = get_ready_sql_condition(&cr).await.expect("SQL");
        let (query, params) = condition.sql_tuple();
        assert!(query.contains("active IS TRUE"), "{query}");
        assert!(query.contains("FROM ir_cron_trigger"), "{query}");
        // both `%(now)s` occurrences carry the parameter
        assert_eq!(params.len(), 2);
    }

    // `_get_all_ready_jobs` selects nothing without a database.
    #[tokio::test]
    async fn test_get_all_ready_jobs_empty() {
        let cr = Cursor::null("unit_base_ir_cron");
        let jobs = get_all_ready_jobs(&cr).await.expect("jobs");
        assert!(jobs.is_empty());
    }

    // `write` on a job that is currently executing (the null cursor cannot
    // grant the row lock): the LockError becomes the "may not be modified"
    // UserError.
    #[tokio::test]
    async fn test_write_locked_job_is_a_user_error() {
        let env = test_env();
        let class = env.registry().get_model("ir.cron").expect("ir.cron class");
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let error = recs
            .call("write", &[Value::Object(vals! {"active": true})], &Object::new())
            .await
            .expect_err("locked");
        assert!(matches!(error, OdooError::UserError(_)), "{error}");
        assert!(error.to_string().contains("may not be modified"), "{error}");
    }

    // Port of `TestIrCron.test_acquire_processed_job`: the job row lock
    // (`FOR NO KEY UPDATE SKIP LOCKED`) needs PostgreSQL.
    #[tokio::test]
    #[ignore = "needs PostgreSQL"]
    async fn test_acquire_processed_job() {
        let cr = Cursor::null("unit_base_ir_cron");
        // With a real database: acquiring a job taken by another worker
        // returns None (SKIP LOCKED), and an already-processed job is not
        // acquired again until it becomes ready once more.
        let job = acquire_one_job(&cr, 1, false).await.expect("acquire");
        assert!(job.is_none());
    }

    // Port of `TestIrCron.method_direct_trigger`: acquires the job with the
    // row lock and processes it in a separate transaction.
    #[tokio::test]
    #[ignore = "needs PostgreSQL"]
    async fn test_cron_direct_trigger() {
        let env = test_env();
        let class = env.registry().get_model("ir.cron").expect("ir.cron class");
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let ret = recs.call("method_direct_trigger", &[], &Object::new()).await.expect("trigger");
        assert!(matches!(ret, Ret::Value(value) if value.is_truthy()));
    }
}
