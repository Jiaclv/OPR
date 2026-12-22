//! Port of `odoo/addons/base/models/ir_profile.py` (unit base-ir-http).
//!
//! `ir.profile` stores the profiling results (`Profiling Result`) and builds
//! the speedscope document of a profile selection; `ir.profile.query` (see
//! [`super::ir_profile_query`]) holds its SQL entries. The speedscope building
//! itself is `odoo_tools::speedscope` (unit tools-g); this file converts the
//! stored JSON entries into the typed entries it consumes.
//!
//! The session parts of `set_profiling` read the request's session
//! (`odoo_http::root::request()`), like a ported controller.

use odoo::prelude::*;
use odoo_orm::prelude::*;
use odoo_http::root;
use odoo_tools::constants::GC_UNLINK_LIMIT;
use odoo_tools::date_utils::{add, RelativeDelta};
use odoo_tools::profiler::make_session;
use odoo_tools::speedscope::{CapturedFrame, ProfileEntry, Speedscope, SpeedscopeParams};

/// `_logger = logging.getLogger(__name__)`.
fn _profile_logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.ir_profile")
}

/// The session key the profiling state is stored under.
const PROFILE_SESSION_KEY: &str = "profile_session";

/// `ir.profile` (a `models.Model`): a profiling result.
pub struct IrProfile;

impl ModelDef for IrProfile {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.profile")
            .description("Profiling Result")
            .order("session desc, id desc")
            // _log_access = False  # avoid useless foreign key on res_user
            .log_access(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::datetime("create_date").string("Creation Date"),
            FieldDef::char("session").string("Session").index(true),
            FieldDef::char("name").string("Description"),
            FieldDef::float("duration")
                .string("Duration")
                .digits((9, 3))
                .help("Real elapsed time"),
            FieldDef::float("cpu_duration")
                .string("CPU Duration")
                .digits((9, 3))
                .help("CPU clock (not including other processes or SQL)"),
            FieldDef::text("init_stack_trace").string("Initial stack trace").prefetch(false),
            FieldDef::text("sql").string("Sql").prefetch(false),
            FieldDef::integer("sql_count").string("Queries Count"),
            FieldDef::text("traces_async").string("Traces Async").prefetch(false),
            FieldDef::text("others").string("others").prefetch(false),
            FieldDef::text("qweb").string("Qweb").prefetch(false),
            FieldDef::integer("entry_count").string("Entry count"),
            FieldDef::one2many("profile_query_ids", "ir.profile.query", "profile_id"),
            FieldDef::binary("speedscope").string("Speedscope").compute("_compute_speedscope"),
            FieldDef::text("speedscope_url").string("Open").compute("_compute_speedscope_url"),
            FieldDef::text("config_url").string("Open profiles config").compute("_compute_config_url"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_gc_profile", _gc_profile).autovacuum(true),
            Method::new("_has_memory_traces", _has_memory_traces),
            Method::new("_get_memory_data", _get_memory_data),
            Method::new("_compute_config_url", _compute_config_url),
            Method::new("_compute_speedscope", _compute_speedscope).depends(&["init_stack_trace"]),
            Method::new("_default_profile_params", _default_profile_params),
            Method::new("_parse_params", _parse_params),
            Method::new("_generate_speedscope", _generate_speedscope),
            Method::new("_add_outputs", _add_outputs),
            Method::new("_compute_speedscope_url", _compute_speedscope_url).depends(&["speedscope"]),
            Method::new("_enabled_until", _enabled_until),
            Method::new("_ensure_sql_query_records", _ensure_sql_query_records),
            Method::new("set_profiling", set_profiling).model(),
            Method::new("action_view_speedscope", action_view_speedscope),
            Method::new("action_open_sql_queries", action_open_sql_queries),
        ]
    }
}

/// The parsed `_parse_params` dict: the switches threaded through the
/// speedscope building (`**params` of the Python signatures).
///
/// The Python dict carries the nine keys of `_parse_params`; the
/// `SpeedscopeParams` of odoo-tools models the ones `make` consumes
/// (`memory_profile` and `profile_aggregation_mode` drive the outputs here,
/// see [`ProfileParams::speedscope`] and [`add_outputs`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileParams {
    /// `constant_time`: hide temporality.
    pub constant_time: bool,
    /// `aggregate_sql`: drop the file part of the sql frames.
    pub aggregate_sql: bool,
    /// `use_execution_context`: use the execution context frames.
    pub use_context: bool,
    /// `combined_profile`: one combined profile of all the keys.
    pub combined_profile: bool,
    /// `sql_no_gap_profile`: one "no gap" profile per sql key.
    pub sql_no_gap_profile: bool,
    /// `sql_density_profile`: one "density" profile per sql key.
    pub sql_density_profile: bool,
    /// `frames_profile`: one frames profile per key.
    pub frames_profile: bool,
    /// `memory_profile`: memory-based outputs.
    pub memory_profile: bool,
    /// `profile_aggregation_mode`: `'tabs'` (one output set per profile) or
    /// `'temporal'` (one set for all).
    pub profile_aggregation_mode: String,
}

impl ProfileParams {
    /// `_parse_params(self, params)`: read the switches out of the given dict
    /// (`params.get(key, default)` through `str2bool`).
    pub fn parse(params: &Object) -> OdooResult<ProfileParams> {
        Ok(ProfileParams {
            constant_time: str2bool_value(params.get("constant_time"), false)?,
            aggregate_sql: str2bool_value(params.get("aggregate_sql"), false)?,
            use_context: str2bool_value(params.get("use_execution_context"), true)?,
            combined_profile: str2bool_value(params.get("combined_profile"), false)?,
            sql_no_gap_profile: str2bool_value(params.get("sql_no_gap_profile"), false)?,
            sql_density_profile: str2bool_value(params.get("sql_density_profile"), false)?,
            frames_profile: str2bool_value(params.get("frames_profile"), false)?,
            memory_profile: str2bool_value(params.get("memory_profile"), false)?,
            profile_aggregation_mode: params
                .get("profile_aggregation_mode")
                .and_then(Value::as_str)
                .unwrap_or("tabs")
                .to_string(),
        })
    }

    /// The dict value the Python code returns and passes around.
    pub fn to_value(&self) -> Value {
        let mut result = Object::new();
        result.insert("constant_time".into(), Value::from(self.constant_time));
        result.insert("aggregate_sql".into(), Value::from(self.aggregate_sql));
        result.insert("use_context".into(), Value::from(self.use_context));
        result.insert("combined_profile".into(), Value::from(self.combined_profile));
        result.insert("sql_no_gap_profile".into(), Value::from(self.sql_no_gap_profile));
        result.insert("sql_density_profile".into(), Value::from(self.sql_density_profile));
        result.insert("frames_profile".into(), Value::from(self.frames_profile));
        result.insert("memory_profile".into(), Value::from(self.memory_profile));
        result.insert(
            "profile_aggregation_mode".into(),
            Value::from(self.profile_aggregation_mode.as_str()),
        );
        Value::Object(result)
    }

    /// The switches `Speedscope::make` consumes; the output-side switches
    /// (`hide_gaps`, `continuous`, `complete`) are set per output in
    /// [`add_outputs`], like the Python `add_output(..., hide_gaps=True,
    /// **params)` calls do.
    pub fn speedscope(&self) -> SpeedscopeParams {
        SpeedscopeParams {
            complete: true,
            use_context: self.use_context,
            constant_time: self.constant_time,
            continuous: true,
            hide_gaps: false,
            aggregate_sql: self.aggregate_sql,
            combined_profile: self.combined_profile,
            sql_no_gap_profile: self.sql_no_gap_profile,
            sql_density_profile: self.sql_density_profile,
            frames_profile: self.frames_profile,
        }
    }
}

/// `str2bool(params.get(key, default))`: an absent key takes the Python
/// default (`False`, or `True` for `use_execution_context`).
fn str2bool_value(value: Option<&Value>, default: bool) -> OdooResult<bool> {
    match value {
        Some(value) => odoo_tools::misc::str2bool(value, None),
        None => Ok(default),
    }
}

/// `json.loads(init_stack_trace)`: the stored 4-tuples
/// `[filename, lineno, name, line]` as `CapturedFrame`s.
fn parse_init_stack_trace(value: &Value) -> OdooResult<Vec<CapturedFrame>> {
    let items = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("the stored init stack trace is not a list"))?;
    let mut frames = Vec::with_capacity(items.len());
    for item in items {
        let parts = item
            .as_slice()
            .ok_or_else(|| OdooError::internal("a stored stack frame is not a list"))?;
        frames.push(CapturedFrame {
            filename: parts.first().and_then(Value::as_str).unwrap_or_default().to_string(),
            lineno: parts.get(1).and_then(Value::to_i64).unwrap_or(0),
            name: parts.get(2).and_then(Value::as_str).unwrap_or_default().to_string(),
            line: parts.get(3).and_then(Value::as_str).unwrap_or_default().to_string(),
        });
    }
    Ok(frames)
}

/// `json.loads(profile.sql)` / `(profile.traces_async)`: the stored entry
/// dicts as `ProfileEntry`s.
fn parse_profile_entries(value: &Value) -> OdooResult<Vec<ProfileEntry>> {
    let items = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("the stored profile entries are not a list"))?;
    let mut entries = Vec::with_capacity(items.len());
    for item in items {
        let entry = item
            .as_object()
            .ok_or_else(|| OdooError::internal("a stored profile entry is not a dict"))?;
        let stack = entry.get("stack").cloned().unwrap_or_else(|| Value::Array(Vec::new()));
        entries.push(ProfileEntry {
            start: entry.get("start").and_then(Value::to_f64).unwrap_or(0.0),
            time: entry.get("time").and_then(Value::to_f64),
            stack: parse_init_stack_trace(&stack)?,
            query: entry.get("query").and_then(Value::as_str).map(str::to_string),
            full_query: entry.get("full_query").and_then(Value::as_str).map(str::to_string),
            memory: entry.get("memory").and_then(Value::to_i64),
            // the `(level, context)` pairs of the execution context
            exec_context: entry.get("exec_context").and_then(Value::as_slice).map(|pairs| {
                pairs
                    .iter()
                    .filter_map(|pair| {
                        let level = pair.idx(0).and_then(Value::to_i64)? as usize;
                        let context = pair.idx(1)?.as_object()?.clone();
                        Some((level, context))
                    })
                    .collect::<Vec<_>>()
            }),
        });
    }
    Ok(entries)
}

odoo_orm::method! {
    /// `@api.autovacuum _gc_profile(self)`: remove profiles older than 30
    /// days.
    ///
    /// :return: `(done, remaining)` -- whether anything was removed and whether
    ///     the vacuum should run again.
    async fn _gc_profile(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let now = odoo_orm::fields_temporal::datetime_now();
        // remove profiles older than 30 days
        let domain = v!([v!(["create_date", "<", Value::Datetime(now - chrono::Duration::days(30))])]);
        let records = recs.sudo(true).search(&domain, 0, Some(GC_UNLINK_LIMIT), Some("")).await?;
        let count = records.len() as i64;
        records.unlink().await?;
        // done, remaining
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from(count),
            Value::from(count == GC_UNLINK_LIMIT),
        ])))
    }
}

odoo_orm::method! {
    /// `_has_memory_traces(self)`: Return True if all profiles have RSS
    /// memory measurements in traces_async.
    async fn _has_memory_traces(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(has_memory_traces(recs).await?.into()))
    }
}

odoo_orm::method! {
    /// `_get_memory_data(self)`: Return baselined RSS memory data points for
    /// the chart.
    async fn _get_memory_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut points: Vec<Value> = Vec::new();
        let mut baseline: Option<i64> = None;
        for profile in recs.iter() {
            let traces_async = profile.get("traces_async").await?;
            if !traces_async.is_truthy() {
                continue;
            }
            let entries = odoo_tools::json::scriptsafe.loads(traces_async.as_str().unwrap_or_default())?;
            for entry in entries.as_slice().unwrap_or(&[]) {
                let mem = entry.get("memory").and_then(Value::to_i64);
                let Some(mem) = mem else {
                    continue;
                };
                if baseline.is_none() {
                    baseline = Some(mem);
                }
                let mut point = Object::new();
                point.insert("timestamp".into(), entry.get("start").cloned().unwrap_or(null));
                point.insert("memory".into(), Value::from(mem - baseline.unwrap_or(mem)));
                point.insert("abs_memory".into(), Value::from(mem));
                points.push(Value::Object(point));
            }
        }
        let mut result = Object::new();
        result.insert("points".into(), Value::Array(points));
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `_compute_config_url(self)`.
    async fn _compute_config_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for profile in recs.iter() {
            let id = profile.ids()[0].as_i64().unwrap_or(0);
            profile.set("config_url", format!("/web/profile_config/{id}")).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.depends('init_stack_trace') _compute_speedscope(self)`.
    async fn _compute_speedscope(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // The params variable is done to control input from the user
        // When expanding this, it should be select from an enum to input only the correct values
        let params = ProfileParams::parse(recs.env().context())?;
        for execution in recs.iter() {
            let bytes = generate_speedscope_bytes(&execution, &params).await?;
            // Python: `execution.speedscope = BinaryBytes(...)`
            execution.set("speedscope", Value::binary(bytes)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_default_profile_params(self)`: the profiler switches inferred from
    /// what the profiles contain.
    async fn _default_profile_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut has_sql = false;
        let mut has_traces = false;
        for profile in recs.iter() {
            has_sql |= profile.get("sql").await?.is_truthy();
            has_traces |= profile.get("traces_async").await?.is_truthy();
        }
        let has_memory = has_memory_traces(recs).await?;
        let mut result = Object::new();
        result.insert("combined_profile".into(), Value::from(has_sql && has_traces));
        result.insert("sql_no_gap_profile".into(), Value::from(has_sql && !has_traces));
        result.insert("sql_density_profile".into(), Value::from(false));
        result.insert("frames_profile".into(), Value::from(has_traces && !has_sql));
        result.insert("memory_profile".into(), Value::from(has_memory));
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `_parse_params(self, params)`: read the profiler switches out of the
    /// given dict.
    async fn _parse_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let params: Value = p.get("params", Value::Object(Object::new()))?;
        p.done()?;
        let _ = recs;
        let params = params
            .as_object()
            .ok_or_else(|| OdooError::internal("_parse_params() expects a dict"))?;
        Ok(Ret::Value(ProfileParams::parse(params)?.to_value()))
    }
}

odoo_orm::method! {
    /// `_generate_speedscope(self, params)`: the speedscope document of the
    /// profile selection, as bytes.
    async fn _generate_speedscope(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let params: Value = p.get("params", Value::Object(Object::new()))?;
        p.done()?;
        let params = params
            .as_object()
            .ok_or_else(|| OdooError::internal("_generate_speedscope() expects the params dict"))?;
        let params = ProfileParams::parse(params)?;
        Ok(Ret::Value(Value::binary(generate_speedscope_bytes(recs, &params).await?)))
    }
}

/// `json.loads(text)`: the stored profiling fields are JSON texts.
fn loads_stored(text: &Value) -> OdooResult<Value> {
    odoo_tools::json::scriptsafe.loads(text.as_str().unwrap_or_default())
}

/// The body of `_generate_speedscope`: build the speedscope JSON and return
/// it encoded (`result.encode('utf-8')`).
async fn generate_speedscope_bytes(recs: &Records, params: &ProfileParams) -> OdooResult<Vec<u8>> {
    // init_stack_trace = self[0].init_stack_trace
    let Some(first) = recs.iter().next() else {
        return Err(OdooError::internal("_generate_speedscope() on an empty recordset"));
    };
    let init_stack_trace = first.get("init_stack_trace").await?;
    for record in recs.iter() {
        if record.get("init_stack_trace").await? != init_stack_trace {
            return Err(OdooError::user(
                "All profiles must have the same initial stack trace to be displayed together.",
            ));
        }
    }
    let frames = parse_init_stack_trace(&loads_stored(&init_stack_trace)?)?;
    let mut sp = Speedscope::new("Speedscope", &frames);
    for profile in recs.iter() {
        let id = profile.ids()[0].as_i64().unwrap_or(0);
        if (params.sql_no_gap_profile || params.sql_density_profile || params.combined_profile)
            && profile.get("sql").await?.is_truthy()
        {
            let sql = profile.get("sql").await?;
            // sp.add(f'sql {profile.id}', json.loads(profile.sql))
            sp.add(&format!("sql {id}"), parse_profile_entries(&loads_stored(&sql)?)?);
        }
        if (params.frames_profile || params.combined_profile || params.memory_profile)
            && profile.get("traces_async").await?.is_truthy()
        {
            let traces_async = profile.get("traces_async").await?;
            // sp.add(f'frames {profile.id}', json.loads(profile.traces_async))
            sp.add(&format!("frames {id}"), parse_profile_entries(&loads_stored(&traces_async)?)?);
        }
        if params.profile_aggregation_mode == "tabs" {
            let name = profile.get("name").await?;
            let suffix = format!("{id} {}", name.to_string());
            add_outputs(&profile, &mut sp, &suffix, params).await?;
        }
    }

    if params.profile_aggregation_mode == "temporal" {
        add_outputs(recs, &mut sp, "all", params).await?;
    }

    // result = json.dumps(sp.make(**params))
    let result = odoo_tools::json::scriptsafe.dumps(&Value::from_json(sp.make(&params.speedscope())));
    Ok(result.as_str().as_bytes().to_vec())
}

odoo_orm::method! {
    /// `_add_outputs(self, sp, suffix, params)`: add the profile outputs of
    /// ``self`` to the speedscope document.
    ///
    /// The `Speedscope` object cannot travel through the calling convention:
    /// the registered form is a signature placeholder, the real body runs
    /// through [`add_outputs`] (called by [`generate_speedscope_bytes`]).
    async fn _add_outputs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _sp: Value = p.get("sp", null)?;
        let _suffix: String = p.get("suffix", String::new())?;
        let _params: Value = p.get("params", Value::Object(Object::new()))?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): ir_profile.py:147 _add_outputs takes the live Speedscope builder -- called internally by generate_speedscope (see add_outputs)")
    }
}

/// The body of `_add_outputs`.
async fn add_outputs(recs: &Records, sp: &mut Speedscope, suffix: &str, params: &ProfileParams) -> OdooResult<()> {
    let sql: Vec<String> = recs
        .iter()
        .map(|profile| format!("sql {}", profile.ids()[0].as_i64().unwrap_or(0)))
        .collect();
    let frames: Vec<String> = recs
        .iter()
        .map(|profile| format!("frames {}", profile.ids()[0].as_i64().unwrap_or(0)))
        .collect();
    let sql_refs: Vec<&str> = sql.iter().map(String::as_str).collect();
    let frames_refs: Vec<&str> = frames.iter().map(String::as_str).collect();

    if params.combined_profile {
        let mut both = sql_refs.clone();
        both.extend(frames_refs.iter().copied());
        sp.add_output(&both, Some(&format!("Combined {suffix}")), &params.speedscope());
    }
    if params.sql_no_gap_profile {
        let mut no_gap = params.speedscope();
        no_gap.hide_gaps = true;
        sp.add_output(&sql_refs, Some(&format!("Sql (no gap) {suffix}")), &no_gap);
    }
    if params.sql_density_profile {
        let mut density = params.speedscope();
        density.continuous = false;
        density.complete = false;
        sp.add_output(&sql_refs, Some(&format!("Sql (density) {suffix}")), &density);
    }
    if params.frames_profile {
        sp.add_output(&frames_refs, Some(&format!("Frames {suffix}")), &params.speedscope());
    }
    if params.memory_profile {
        sp.add_memory_output(&frames_refs, Some(&format!("Memory {suffix}")), &params.speedscope());
    }
    Ok(())
}

odoo_orm::method! {
    /// `@api.depends('speedscope') _compute_speedscope_url(self)`.
    async fn _compute_speedscope_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for profile in recs.iter() {
            let id = profile.ids()[0].as_i64().unwrap_or(0);
            profile.set("speedscope_url", format!("/web/speedscope/{id}")).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_enabled_until(self)`: If the profiling is enabled, return until when
    /// it is enabled. Otherwise return ``None``.
    async fn _enabled_until(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let limit = match recs
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[v!("base.profiling_enabled_until")], &Object::new())
            .await?
        {
            Ret::Value(value) => value.to_string(),
            _ => String::new(),
        };
        // return limit if str(fields.Datetime.now()) < limit else None
        let now = odoo_orm::fields_temporal::datetime_now()
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        if now.as_str() < limit.as_str() {
            Ok(Ret::Value(Value::from(limit)))
        } else {
            Ok(Ret::Value(null))
        }
    }
}

odoo_orm::method! {
    /// `_ensure_sql_query_records(self)`: create the `ir.profile.query` rows
    /// of the profiles that carry SQL entries but no query record yet.
    async fn _ensure_sql_query_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ids: Vec<Value> = recs.ids().iter().map(Id::to_value).collect();
        let domain = v!([
            v!(["id", "in", Value::from(ids)]),
            v!(["sql_count", ">", 0]),
            v!(["profile_query_ids", "=", false]),
        ]);
        let profiles_with_missing_queries = recs.search(&domain, 0, None, None).await?;
        let mut vals_list: Vec<Object> = Vec::new();
        for profile in profiles_with_missing_queries.iter() {
            let sql = profile.get("sql").await?;
            let profile_id = profile.ids()[0].to_value();
            let queries = odoo_tools::json::scriptsafe.loads(sql.as_str().unwrap_or_default())?;
            for query in queries.as_slice().unwrap_or(&[]) {
                let mut vals = Object::new();
                vals.insert("profile_id".into(), profile_id.clone());
                vals.insert("query".into(), query.get("query").cloned().unwrap_or(null));
                vals.insert("full_query".into(), query.get("full_query").cloned().unwrap_or(null));
                vals.insert("time".into(), query.get("time").cloned().unwrap_or(null));
                vals_list.push(vals);
            }
        }
        recs.model("ir.profile.query").sudo(true).create(vals_list).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.model set_profiling(self, profile=None, collectors=None, params=None)`:
    /// Enable or disable profiling for the current user.
    ///
    /// :param profile: ``True`` to enable profiling, ``False`` to disable it.
    /// :param list collectors: optional list of collectors to use (string)
    /// :param dict params: optional parameters set on the profiler object
    async fn set_profiling(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let profile: Option<Value> = p.opt("profile")?;
        let collectors: Option<Value> = p.opt("collectors")?;
        let params: Option<Value> = p.opt("params")?;
        p.done()?;
        let request = root::request_opt().ok_or_else(|| {
            OdooError::internal("set_profiling needs a request (the session holds the profiler state)")
        })?;
        // Note: parameters are coming from a rpc calls or route param (public user),
        // meaning that corresponding session variables are client-defined.
        // This allows to activate any profiler, but can be
        // dangerous handling request.session.profile_collectors/profile_params.
        if profile.as_ref().is_some_and(Value::is_truthy) {
            let limit = match recs.call("_enabled_until", &[], &Object::new()).await? {
                Ret::Value(limit) => limit,
                _ => return Err(OdooError::internal("_enabled_until() did not return a value")),
            };
            let user_name = recs.env().user().get("name").await?;
            _profile_logger().info(format!("User {} started profiling", user_name.to_string()));
            if !limit.is_truthy() {
                let mut session = request.session();
                session.set(PROFILE_SESSION_KEY, null);
                request.set_session(session);
                if recs.env().is_system().await? {
                    return Ok(Ret::Value(v!({
                        "type": "ir.actions.act_window",
                        "view_mode": "form",
                        "res_model": "base.enable.profiling.wizard",
                        "target": "new",
                        "views": v!([v!([false, "form"])]),
                    })));
                }
                return Err(OdooError::user(
                    "Profiling is not enabled on this database. Please contact an administrator.",
                ));
            }
            let mut session = request.session();
            if !session.contains(PROFILE_SESSION_KEY) || session.get(PROFILE_SESSION_KEY).map_or(true, Value::is_null) {
                session.set(PROFILE_SESSION_KEY, make_session(&user_name.to_string()));
                session.set("profile_expiration", limit);
                if session.get("profile_collectors").map_or(true, Value::is_null) {
                    session.set("profile_collectors", Value::Array(Vec::new()));
                }
                if session.get("profile_params").map_or(true, Value::is_null) {
                    session.set("profile_params", Value::Object(Object::new()));
                }
            }
            request.set_session(session);
        } else if profile.is_some() {
            let mut session = request.session();
            session.set(PROFILE_SESSION_KEY, null);
            request.set_session(session);
        }

        if let Some(collectors) = collectors {
            let mut session = request.session();
            session.set("profile_collectors", collectors);
            request.set_session(session);
        }

        if let Some(params) = params {
            let mut session = request.session();
            session.set("profile_params", params);
            request.set_session(session);
        }

        let session = request.session();
        Ok(Ret::Value(v!({
            "session": session.get(PROFILE_SESSION_KEY).cloned().unwrap_or(null),
            "collectors": session.get("profile_collectors").cloned().unwrap_or(null),
            "params": session.get("profile_params").cloned().unwrap_or(null),
        })))
    }
}

odoo_orm::method! {
    /// `action_view_speedscope(self)`: open the profile config of the
    /// selection.
    async fn action_view_speedscope(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ids = recs
            .iter()
            .map(|profile| profile.ids()[0].as_i64().unwrap_or(0).to_string())
            .collect::<Vec<_>>()
            .join(",");
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_url",
            "url": format!("/web/profile_config/{ids}"),
            "target": "new",
        })))
    }
}

odoo_orm::method! {
    /// `action_open_sql_queries(self)`: ensure the query rows exist, then open
    /// them.
    async fn action_open_sql_queries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("_ensure_sql_query_records", &[], &Object::new()).await?;
        let ids: Vec<Value> = recs.ids().iter().map(Id::to_value).collect();
        Ok(Ret::Value(v!({
            "name": "SQL queries",
            "type": "ir.actions.act_window",
            "res_model": "ir.profile.query",
            "view_mode": "list,form",
            "domain": v!([v!(["profile_id", "in", Value::from(ids)])]),
        })))
    }
}

/// `_has_memory_traces` on a recordset, the shared body (used by
/// `_default_profile_params` too).
async fn has_memory_traces(recs: &Records) -> OdooResult<bool> {
    for profile in recs.iter() {
        let traces_async = profile.get("traces_async").await?;
        if !traces_async.is_truthy() {
            return Ok(false);
        }
        let entries = odoo_tools::json::scriptsafe.loads(traces_async.as_str().unwrap_or_default())?;
        if entries.as_slice().is_none_or(|items| items.is_empty()) {
            return Ok(false);
        }
        let first = entries.as_slice().and_then(|items| items.first());
        if first.and_then(|entry| entry.get("memory").cloned()).is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `base.enable.profiling.wizard` (a `models.TransientModel`): enable
/// profiling for some time.
pub struct BaseEnableProfilingWizard;

impl ModelDef for BaseEnableProfilingWizard {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.enable.profiling.wizard")
            .transient()
            .description("Enable profiling for some time")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::selection(
                "duration",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("minutes_5".to_string(), "5 Minutes".to_string()),
                    ("hours_1".to_string(), "1 Hour".to_string()),
                    ("days_1".to_string(), "1 Day".to_string()),
                    ("months_1".to_string(), "1 Month".to_string()),
                ]),
            )
            .string("Enable profiling for"),
            FieldDef::datetime("expiration")
                .string("Enable profiling until")
                .compute("_compute_expiration")
                .store(true)
                .readonly(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_expiration", _compute_expiration).depends(&["duration"]),
            Method::new("submit", submit),
        ]
    }
}

odoo_orm::method! {
    /// `@api.depends('duration') _compute_expiration(self)`: the datetime the
    /// profiling stays enabled until.
    async fn _compute_expiration(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let duration = record.get("duration").await?;
            // (record.duration or 'days_0').split('_')
            let duration = duration.as_str().unwrap_or("days_0").to_string();
            let Some((unit, quantity)) = duration.split_once('_') else {
                return Err(OdooError::internal(format!("invalid duration {duration:?}")));
            };
            let quantity: i64 = quantity
                .parse()
                .map_err(|_| OdooError::internal(format!("invalid duration {duration:?}")))?;
            // relativedelta(**{unit: int(quantity)})
            let delta = match unit {
                "minutes" => RelativeDelta::minutes(quantity),
                "hours" => RelativeDelta::hours(quantity),
                "days" => RelativeDelta::days(quantity),
                "months" => RelativeDelta::months(quantity),
                _ => return Err(OdooError::internal(format!("invalid duration {duration:?}"))),
            };
            let expiration = add(odoo_orm::fields_temporal::datetime_now(), delta)?;
            record.set("expiration", Value::Datetime(expiration)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `submit(self)`: store the expiration on the config parameter and close
    /// the wizard.
    async fn submit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let expiration = recs.get("expiration").await?;
        recs.model("ir.config_parameter")
            .call("set_str", &[v!("base.profiling_enabled_until"), expiration], &Object::new())
            .await?;
        // return False
        Ok(Ret::Value(Value::from(false)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::MethodChain;
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    /// A minimal single-threaded executor for the async fixtures (the futures
    /// of these tests never wait on I/O).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        loop {
            match future.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(output) => return output,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// Add `method` to the chain of its name (`first`: the most-derived end).
    fn chain_push(chains: &mut Vec<(String, Vec<Method>)>, method: Method, first: bool) {
        if let Some((_, bucket)) = chains.iter_mut().find(|(name, _)| *name == method.name) {
            if first {
                bucket.insert(0, method);
            } else {
                bucket.push(method);
            }
        } else {
            chains.push((method.name.to_string(), vec![method]));
        }
    }

    /// A fixture class composed from a `ModelDef`: its fields and methods,
    /// plus the BaseModel method chains (the field access and dispatch resolve
    /// through them without a database) and the log-access columns.
    fn fixture_class(model: &(impl ModelDef + ?Sized)) -> Arc<odoo_orm::model_class::ModelClass> {
        let meta = model.meta();
        let name = meta.name.clone().expect("fixture model has a _name");
        let log_access = meta.log_access;
        let mut class = odoo_orm::model_class::ModelClass::new(name.clone(), meta);
        let mut fields: Vec<odoo_orm::fields::FieldDef> = Vec::new();
        fields.push(odoo_orm::fields::FieldDef::id());
        if log_access {
            // the log-access columns the composition of a defining class adds
            // (models.py:304-313)
            fields.extend(odoo_orm::model_classes::magic_log_access_fields());
        }
        fields.extend(model.fields());
        for mut field in fields {
            // the composition step of the registry (fields.rs): the field
            // carries its model name (the cache keys are per model)
            let field_name = field.name.clone();
            field.setup_attrs(&name, &field_name);
            class.fields.insert(field.name.clone(), field);
        }
        // the base chains are the last implementations of the MRO; the unit's
        // methods are the most-derived ones
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            chain_push(&mut chains, method, false);
        }
        for method in model.methods() {
            chain_push(&mut chains, method, true);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        Arc::new(class)
    }

    /// A minimal model with the BaseModel chains and the given extra methods
    /// (the hand-built classes of the fixture registries: `res.users`,
    /// `ir.default`).
    fn bare_class(
        name: &str,
        methods: &[(&'static str, odoo_orm::method::MethodFn)],
    ) -> Arc<odoo_orm::model_class::ModelClass> {
        let mut class = odoo_orm::model_class::ModelClass::new(
            name.to_string(),
            odoo_orm::model_class::ModelMeta::new(name),
        );
        class.fields.insert("id".into(), odoo_orm::fields::FieldDef::id());
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            chain_push(&mut chains, method, false);
        }
        for (name, func) in methods {
            chain_push(&mut chains, Method::new(name, *func), true);
        }
        for (name, bucket) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(bucket)));
        }
        Arc::new(class)
    }

    // `ir.default._get_model_defaults(model)`: no defaults in the fixture.
    odoo_orm::method! {
        async fn test_get_model_defaults(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _model: String = p.get("model", String::new())?;
            p.done()?;
            Ok(Ret::Value(Value::Array(Vec::new())))
        }
    }

    /// A registry with `ir.profile` composed from the `ModelDef` (no database
    /// involved: the tests write the cache directly, on a null cursor). The
    /// companion models the ORM reaches (log-field comodel, model defaults)
    /// are registered as fixtures.
    fn profile_env() -> (Environment, Arc<odoo_orm::model_class::ModelClass>) {
        let mut registry = Registry::init("test_db_ir_profile", Vec::new());
        let class = fixture_class(&IrProfile);
        registry.set_model("ir.profile", class.clone());
        registry.set_model("res.users", bare_class("res.users", &[]));
        registry.set_model(
            "ir.default",
            bare_class("ir.default", &[("_get_model_defaults", test_get_model_defaults)]),
        );
        let env = Environment::null_cursor(Arc::new(registry));
        (env, class)
    }

    /// One profile record with the given stored fields (cache only).
    fn profile_with(traces_async: &str, sql: &str) -> Records {
        let (env, class) = profile_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        block_on(async {
            recs.set("traces_async", traces_async).await.unwrap();
            recs.set("sql", sql).await.unwrap();
        });
        recs
    }

    /// The `_parse_params` defaults of an empty dict (the context of a plain
    /// request).
    #[test]
    fn parse_params_defaults() {
        let params = ProfileParams::parse(&Object::new()).unwrap();
        assert!(!params.constant_time);
        assert!(!params.aggregate_sql);
        assert!(params.use_context);
        assert!(!params.combined_profile);
        assert!(!params.sql_no_gap_profile);
        assert!(!params.sql_density_profile);
        assert!(!params.frames_profile);
        assert!(!params.memory_profile);
        assert_eq!(params.profile_aggregation_mode, "tabs");
    }

    /// `_parse_params` reads `str2bool` strings, like a client-provided
    /// context does.
    #[test]
    fn parse_params_reads_str2bool() {
        let mut params = Object::new();
        params.insert("constant_time".into(), v!("1"));
        params.insert("aggregate_sql".into(), v!("false"));
        params.insert("use_execution_context".into(), v!("0"));
        params.insert("frames_profile".into(), v!("true"));
        params.insert("profile_aggregation_mode".into(), v!("temporal"));
        let parsed = ProfileParams::parse(&params).unwrap();
        assert!(parsed.constant_time);
        assert!(!parsed.aggregate_sql);
        assert!(!parsed.use_context);
        assert!(parsed.frames_profile);
        assert_eq!(parsed.profile_aggregation_mode, "temporal");

        // booleans pass through str2bool unchanged
        let mut bools = Object::new();
        bools.insert("memory_profile".into(), Value::from(true));
        assert!(ProfileParams::parse(&bools).unwrap().memory_profile);
    }

    /// `_has_memory_traces`: every profile needs a memory measurement in its
    /// first trace entry.
    #[test]
    fn has_memory_traces() {
        let with_memory = profile_with(
            r#"[{"start": 1.0, "memory": 100}, {"start": 2.0}]"#,
            "",
        );
        let ret = block_on(with_memory.call("_has_memory_traces", &[], &Object::new())).unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, Value::from(true));

        // no memory key at all
        let without_memory = profile_with(r#"[{"start": 1.0}]"#, "");
        let ret = block_on(without_memory.call("_has_memory_traces", &[], &Object::new())).unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, Value::from(false));

        // no traces: not all profiles have measurements
        let empty = profile_with("", "");
        let ret = block_on(empty.call("_has_memory_traces", &[], &Object::new())).unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, Value::from(false));
    }

    /// `_get_memory_data`: the points are baselined on the first measurement.
    #[test]
    fn get_memory_data_baselines_the_first_point() {
        let recs = profile_with(r#"[{"start": 1.0, "memory": 100}, {"start": 2.0, "memory": 150}]"#, "");
        let ret = block_on(recs.call("_get_memory_data", &[], &Object::new())).unwrap();
        let Ret::Value(result) = ret else { panic!("expected a value") };
        let points = result.get("points").and_then(Value::as_slice).unwrap();
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].get("timestamp").and_then(Value::to_f64), Some(1.0));
        assert_eq!(points[0].get("memory").and_then(Value::to_i64), Some(0));
        assert_eq!(points[0].get("abs_memory").and_then(Value::to_i64), Some(100));
        assert_eq!(points[1].get("memory").and_then(Value::to_i64), Some(50));
        assert_eq!(points[1].get("abs_memory").and_then(Value::to_i64), Some(150));
    }

    /// `_default_profile_params` infers the switches from the contents.
    #[test]
    fn default_profile_params() {
        // sql only
        let sql_only = profile_with("", "[{\"query\": \"SELECT 1\"}]");
        let ret = block_on(sql_only.call("_default_profile_params", &[], &Object::new())).unwrap();
        let Ret::Value(params) = ret else { panic!("expected a value") };
        assert_eq!(params.get("combined_profile").map(Value::is_truthy), Some(false));
        assert_eq!(params.get("sql_no_gap_profile").map(Value::is_truthy), Some(true));
        assert_eq!(params.get("frames_profile").map(Value::is_truthy), Some(false));

        // traces only
        let traces_only = profile_with(r#"[{"start": 1.0}]"#, "");
        let ret = block_on(traces_only.call("_default_profile_params", &[], &Object::new())).unwrap();
        let Ret::Value(params) = ret else { panic!("expected a value") };
        assert_eq!(params.get("frames_profile").map(Value::is_truthy), Some(true));
        assert_eq!(params.get("sql_no_gap_profile").map(Value::is_truthy), Some(false));

        // empty profile: nothing enabled
        let empty = profile_with("", "");
        let ret = block_on(empty.call("_default_profile_params", &[], &Object::new())).unwrap();
        let Ret::Value(params) = ret else { panic!("expected a value") };
        for key in ["combined_profile", "sql_no_gap_profile", "frames_profile", "memory_profile"] {
            assert_eq!(params.get(key).map(Value::is_truthy), Some(false), "{key}");
        }
    }

    /// `_generate_speedscope` refuses profiles with different init stack
    /// traces (a `UserError`).
    #[test]
    fn generate_speedscope_requires_the_same_init_stack_trace() {
        let (env, class) = profile_env();
        let recs = Records::new(env, class, vec![Id::Db(1), Id::Db(2)]);
        block_on(async {
            // per-record values (recs.set writes the same value for every
            // record, the mismatch needs the iterator)
            for (index, record) in recs.iter().enumerate() {
                let stack = format!("[[\"/a{index}.py\", 1, \"f\", \"pass\"]]");
                record.set("init_stack_trace", stack).await.unwrap();
            }
        });
        let err = block_on(recs.call(
            "_generate_speedscope",
            &[v!({})],
            &Object::new(),
        ))
        .unwrap_err();
        assert!(
            err.to_string().contains("same initial stack trace"),
            "{err}"
        );
    }

    /// `_generate_speedscope` builds the speedscope JSON of the frames.
    #[test]
    fn generate_speedscope_builds_the_document() {
        let recs = profile_with(
            r#"[[ "/f.py", 1, "init", "init()" ]]"#,
            "",
        );
        // the traces are set on the same record (one profile): reuse
        // `traces_async` as the entries and the init stack trace; `name` is
        // read by the tabs aggregation (`f'{profile.id} {profile.name}'`)
        block_on(async {
            recs.set("init_stack_trace", r#"[[ "/f.py", 1, "init", "init()" ]]"#).await.unwrap();
            recs.set(
                "traces_async",
                r#"[{"start": 0.0, "time": 0.1, "stack": [["/f.py", 1, "init", "init()"]]}]"#,
            )
            .await
            .unwrap();
            recs.set("name", "/web/login?").await.unwrap();
        });
        let ret = block_on(recs.call(
            "_generate_speedscope",
            &[v!({"frames_profile": true, "profile_aggregation_mode": "tabs"})],
            &Object::new(),
        ))
        .unwrap();
        let Ret::Value(document) = ret else { panic!("expected a value") };
        let Value::Binary(bytes) = &document else { panic!("expected bytes") };
        let parsed = odoo_tools::json::scriptsafe
            .loads(std::str::from_utf8(bytes).unwrap())
            .unwrap();
        // the speedscope file format: the schema, the shared frames and the
        // profiles
        assert!(parsed.get("$schema").is_some(), "{}", parsed);
        assert!(parsed.get("shared").is_some(), "{}", parsed);
        assert!(parsed.get("profiles").is_some(), "{}", parsed);
    }

    /// `_compute_expiration` of the wizard: `minutes_5` → now + 5 minutes.
    #[test]
    fn compute_expiration() {
        let mut registry = Registry::init("test_db_profiling_wizard", Vec::new());
        let class = fixture_class(&BaseEnableProfilingWizard);
        registry.set_model("base.enable.profiling.wizard", class.clone());
        registry.set_model("res.users", bare_class("res.users", &[]));
        registry.set_model(
            "ir.default",
            bare_class("ir.default", &[("_get_model_defaults", test_get_model_defaults)]),
        );
        let env = Environment::null_cursor(Arc::new(registry));
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        block_on(recs.set("duration", Value::from("hours_1"))).unwrap();
        block_on(recs.call("_compute_expiration", &[], &Object::new())).unwrap();
        let expiration = block_on(recs.get("expiration")).unwrap().as_datetime().unwrap();
        let expected = odoo_orm::fields_temporal::datetime_now() + chrono::Duration::hours(1);
        let drift = (expiration - expected).num_seconds().abs();
        assert!(drift < 5, "expiration {expiration} vs now+1h {expected}");

        // an empty duration falls back on `days_0` (no shift)
        block_on(recs.set("duration", Value::Null)).unwrap();
        block_on(recs.call("_compute_expiration", &[], &Object::new())).unwrap();
        let expiration = block_on(recs.get("expiration")).unwrap().as_datetime().unwrap();
        let now = odoo_orm::fields_temporal::datetime_now();
        assert!((expiration - now).num_seconds().abs() < 5, "expiration {expiration} vs now {now}");
    }

    /// `submit` writes the expiration and returns False like the Python (the
    /// wizard closes), exercised against a recording `ir.config_parameter`.
    #[test]
    fn submit_returns_false() {
        // the recording set_str of the test's ir.config_parameter
        odoo_orm::method! {
            async fn test_set_str(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                let _ = (recs, kwargs);
                let mut p = Params::new(args, kwargs);
                let _name: String = p.get("name", String::new())?;
                let _value: Option<Value> = p.opt("value")?;
                p.done()?;
                Ok(Ret::Value(Value::from(true)))
            }
        }

        let mut registry = Registry::init("test_db_profiling_wizard_submit", Vec::new());
        let class = fixture_class(&BaseEnableProfilingWizard);
        registry.set_model("base.enable.profiling.wizard", class.clone());
        // an ir.config_parameter whose set_str records the call
        let mut icp = odoo_orm::model_class::ModelClass::new(
            "ir.config_parameter",
            odoo_orm::model_class::ModelMeta::new("ir.config_parameter"),
        );
        icp.methods.insert(
            "set_str".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("set_str", test_set_str).model()])),
        );
        registry.set_model("ir.config_parameter", Arc::new(icp));
        registry.set_model("res.users", bare_class("res.users", &[]));
        registry.set_model(
            "ir.default",
            bare_class("ir.default", &[("_get_model_defaults", test_get_model_defaults)]),
        );
        let env = Environment::null_cursor(Arc::new(registry));
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        block_on(recs.set("expiration", Value::from("2027-01-01 00:00:00"))).unwrap();
        let ret = block_on(recs.call("submit", &[], &Object::new())).unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, Value::from(false));
    }
}
