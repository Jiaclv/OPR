//! Port of `odoo/tools/profiler.py` (unit: tools-g).
//!
//! The Python profiler collects call stacks through `sys.setprofile` /
//! `threading.setprofile` hooks and reads thread attributes
//! (`exec_context`, `query_hooks`, `profile_hooks`, `qweb_hooks`,
//! `dbname`, `profiler_params`). Rust has no interpreter hooks and no thread
//! attributes, so:
//! - the data structures and the flow (collectors, entries, limits, qweb
//!   tracking, `ExecutionContext`, the `Speedscope` hand-off) are ported;
//! - every collection point that needs a live interpreter frame
//!   (`get_current_frame`, `_get_stack_trace`, `stack_size`, `force_hook`,
//!   the frame capture of `Collector.add`, `ExecutionContext.enter`,
//!   `PeriodicCollector.add`, `Profiler.start`/`end`) is a `todo!()`;
//! - `SQLCollector` is provided as a pure counting wrapper whose `hook`
//!   records the query entries and returns the `update_sample` closure; the
//!   interception of `Cursor::execute` is the caller's responsibility;
//! - thread attributes become constructor parameters or thread-locals
//!   (`ExecutionContext` uses a thread-local for the exec context stack).
//!
//! `psutil.Process` / `memory_info()` and `gc.disabling_gc` have no
//! equivalent here and are dropped (the memory branch of the periodic
//! collector is a `todo!()`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::Local;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize as _;
use serde_json::{Map, Value as Json};

use odoo::prelude::*;
use odoo::sql_db::{mogrify, Cursor};

use crate::speedscope::CapturedFrame;

/// `real_time` (the un-patched `time.time`).
pub fn real_time() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// `real_cpu_time` (`time.thread_time`): the CPU time of the current thread.
pub fn real_cpu_time() -> f64 {
    todo!("TODO(port): profiler.py:26 time.thread_time has no Rust equivalent")
}

/// `_format_stack(stack)`: the captured frames as JSON lists
/// (`[filename, lineno, name, line]`), as `json.dumps` receives them.
pub fn _format_stack(stack: &[CapturedFrame]) -> Vec<Json> {
    stack
        .iter()
        .map(|frame| {
            Json::from(vec![
                Json::from(frame.filename.clone()),
                Json::from(frame.lineno),
                Json::from(frame.name.clone()),
                Json::from(frame.line.clone()),
            ])
        })
        .collect()
}

/// A live interpreter frame. Rust has no equivalent (`sys._getframe`,
/// `frame.f_back`, `frame.f_locals` do not exist); the empty type exists
/// only so the signatures of the capture helpers can be kept with `todo!()`
/// bodies.
#[derive(Debug, Clone, Copy)]
pub struct LiveFrame;

/// `get_current_frame(thread=None)`: the current frame of the calling thread
/// (or of the given thread), skipping the frames of this file.
pub fn get_current_frame(_thread: Option<LiveFrame>) -> LiveFrame {
    todo!("TODO(port): profiler.py:33 uses sys._current_frames/sys._getframe — no Python frames in Rust")
}

/// `_get_stack_trace(frame, limit_frame=None)`: walk `frame.f_back` up to
/// `limit_frame` and reverse the captured frames.
pub fn _get_stack_trace(_frame: &LiveFrame, _limit_frame: Option<&LiveFrame>) -> Vec<CapturedFrame> {
    todo!("TODO(port): profiler.py:43 walks frame.f_back — no Python frames in Rust")
}

/// `stack_size()`: the number of frames of the current call stack.
pub fn stack_size() -> usize {
    todo!("TODO(port): profiler.py:56 walks frame.f_back — no Python frames in Rust")
}

/// `make_session(name='')`: the session description grouping profiles.
pub fn make_session(name: &str) -> String {
    format!("{} {name}", Local::now().format("%Y-%m-%d %H:%M:%S"))
}

/// `force_hook()`: force the periodic profiling collectors of the current
/// thread to generate a stack trace.
pub fn force_hook() {
    todo!("TODO(port): profiler.py:69 calls the thread profile_hooks — no thread attributes in Rust")
}

// ---------------------------------------------------------------------------
// The collected entries and the shared profiler state
// ---------------------------------------------------------------------------

/// One collected entry (the Python entry `dict`): `start`, `stack`, and
/// optionally `time`, `exec_context`, `query`/`full_query`, `memory` and the
/// qweb `results` payload.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub start: f64,
    pub time: Option<f64>,
    pub stack: Vec<CapturedFrame>,
    /// `(level, context)` pairs ordered by level (the thread `exec_context`).
    pub exec_context: Option<Vec<(usize, Object)>>,
    pub query: Option<String>,
    pub full_query: Option<String>,
    /// the process RSS in bytes (memory profiling)
    pub memory: Option<i64>,
    /// the `{'archs': ..., 'data': [...]}` payload of the qweb collector
    pub results: Option<Json>,
}

/// The profiler state the collectors read and mutate (`self.profiler.<attr>`).
#[derive(Debug, Clone, Default)]
pub struct ProfilerShared {
    pub start_time: f64,
    pub counter: usize,
    pub entry_count_limit: usize,
    pub time_limit: f64,
    /// set when the Python `add` would have called `self.profiler.end()`
    /// (the caller drives the end from this flag)
    pub end_requested: bool,
}

/// The `filecache` of the profiler: frame filename → its lines (or `None`
/// when the file could not be read).
pub type FileCache = HashMap<String, Option<Vec<String>>>;

/// The filecache lookup of `_add_file_lines` (profiler.py:621-629):
/// `tools.file_open(filename, filter_ext=('.py',))` + `f.readlines()`, with
/// `(ValueError, FileNotFoundError)` — and every other open failure, which
/// the Rust error type cannot distinguish — giving `None`. Python opens the
/// file in text mode: UTF-8 with universal newlines; the line terminators
/// are kept, like `readlines()` does.
fn file_lines<'a>(filecache: &'a mut FileCache, filename: &str) -> &'a Option<Vec<String>> {
    use std::io::Read as _;
    filecache.entry(filename.to_string()).or_insert_with(|| {
        crate::misc::file_open(filename, "r", &[".py"], &[])
            .ok()
            .and_then(|mut file| {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).ok()?;
                let content = String::from_utf8(bytes).ok()?;
                let content = content.replace("\r\n", "\n").replace('\r', "\n");
                Some(content.split_inclusive('\n').map(str::to_string).collect::<Vec<String>>())
            })
    })
}

thread_local! {
    /// the `exec_context` attribute of the current thread
    static EXEC_CONTEXT: RefCell<Vec<(usize, Object)>> = const { RefCell::new(Vec::new()) };
}

/// The `exec_context` attribute of the current thread.
pub fn current_exec_context() -> Vec<(usize, Object)> {
    EXEC_CONTEXT.with(|context| context.borrow().clone())
}

// ---------------------------------------------------------------------------
// Collector (the base class)
// ---------------------------------------------------------------------------

/// The base of every collector (`class Collector`): the entries, the limits
/// handling and the postprocessing.
#[derive(Debug, Default)]
pub struct CollectorBase {
    processed: bool,
    entries: Option<Vec<Entry>>,
    processed_entries: Vec<Entry>,
}

impl CollectorBase {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Collector.add(entry=None, frame=None, check_limit=True)`: add an
    /// entry. The stack capture (`get_current_frame` / `_get_stack_trace`)
    /// has no Rust equivalent and is a `todo!()`; callers that already hold
    /// a filled entry (like `SQLCollector.hook`) go through
    /// [`CollectorBase::push_entry`] instead.
    pub fn add(&mut self, entry: Option<Entry>, frame: Option<LiveFrame>, shared: &mut ProfilerShared, check_limit: bool) -> Option<Entry> {
        let exceeded_entry_count = shared.entry_count_limit > 0 && shared.counter >= shared.entry_count_limit;
        let exceeded_time_limit = shared.time_limit > 0.0 && shared.time_limit < real_time() - shared.start_time;
        if check_limit && exceeded_entry_count && exceeded_time_limit {
            // self.profiler.end() — the caller drives the end from the flag
            shared.end_requested = true;
            return None;
        }
        shared.counter += 1;
        let mut entry = entry.unwrap_or_default();
        if entry.start == 0.0 {
            // 'start' not in entry
            entry.start = real_time();
        }
        if entry.stack.is_empty() {
            let _ = frame;
            todo!("TODO(port): profiler.py:137 uses get_current_frame/_get_stack_trace — no Python frames in Rust")
        }
        if entry.exec_context.is_none() {
            // getattr(self.profiler.init_thread, 'exec_context', ())
            entry.exec_context = Some(current_exec_context());
        }
        self.entries.get_or_insert_with(Vec::new).push(entry.clone());
        Some(entry)
    }

    /// Append a complete entry without the frame capture (used by
    /// [`SQLCollector::hook`], whose interception is the caller's
    /// responsibility). Returns the index of the entry.
    pub fn push_entry(&mut self, entry: Entry) -> usize {
        let entries = self.entries.get_or_insert_with(Vec::new);
        entries.push(entry);
        entries.len() - 1
    }

    /// `Collector.post_process()`: fill in the source line of every captured
    /// frame, from the profiler's `filecache` (the Python post_process reads
    /// `self.profiler.filecache` through `_add_file_lines`).
    pub fn post_process(&mut self, filecache: &mut FileCache) {
        let Some(entries) = &mut self.entries else { return };
        for entry in entries.iter_mut() {
            for frame in entry.stack.iter_mut() {
                if frame.line != "" {
                    continue;
                }
                if frame.lineno == 0 {
                    continue;
                }
                // retrieve file lines from the filecache
                let filelines = file_lines(filecache, &frame.filename);
                // fill in the line (Python's `filelines[lineno - 1]` would
                // raise IndexError past the end of the file; skip instead)
                if let Some(filelines) = filelines {
                    if let Some(line) = filelines.get(frame.lineno as usize - 1) {
                        frame.line = line.clone();
                    }
                }
            }
        }
    }

    /// `Collector.entries`: the entries after postprocessing (the raw entries
    /// are dropped, like the Python `_entries = None`).
    pub fn entries(&mut self) -> &[Entry] {
        if !self.processed {
            // the Python post_process reads the *profiler's* filecache; the
            // collector does not hold it, so a fresh cache is filled here
            self.post_process(&mut FileCache::new());
            self.processed_entries = self.entries.take().unwrap_or_default();
            self.processed = true;
        }
        &self.processed_entries
    }

    /// `Collector.summary()`.
    pub fn summary(&self, name: Option<&str>) -> String {
        format!("========== {} ========== \n Entries: {}", name.unwrap_or("None"), self.entries.as_ref().map(Vec::len).unwrap_or(0))
    }
}

// ---------------------------------------------------------------------------
// SQLCollector
// ---------------------------------------------------------------------------

/// `SQLCollector`: saves all executed queries in the current thread with the
/// call stack. The interception of `Cursor::execute` is the caller's
/// responsibility (the thread `query_hooks` do not exist in Rust); `hook`
/// records the entry and returns the `update_sample` closure, exactly what
/// the Python hook hands back to the cursor.
#[derive(Debug, Default)]
pub struct SQLCollector {
    pub base: CollectorBase,
}

impl SQLCollector {
    /// the class `name` / `_store` attribute
    pub fn name(&self) -> Option<&'static str> {
        Some("sql")
    }

    /// `start`: append `self.hook` to the thread's `query_hooks` (no thread
    /// attributes in Rust: the caller registers [`SQLCollector::hook`] itself).
    pub fn start(&self) {}

    /// `stop`.
    pub fn stop(&self) {}

    /// `hook(cr, query, params, query_start, query_time)`: build the entry
    /// (`query`, `full_query` = `cr._format(query, params)`, start, time),
    /// record it and return the `update_sample` closure setting the final
    /// duration. The entry's call stack is left empty: there is no frame
    /// capture in Rust (the caller attaches one if needed).
    pub fn hook(&mut self, query: &str, params: &[Value], query_start: f64, query_time: f64) -> OdooResult<impl FnMut(f64) + '_> {
        let full_query = mogrify(query, params)?;
        let entry = Entry {
            start: query_start,
            time: Some(query_time),
            query: Some(query.to_string()),
            full_query: Some(full_query),
            ..Default::default()
        };
        let sample = self.base.push_entry(entry);
        Ok(move |delay| {
            if let Some(entry) = self.base.entries.as_mut().and_then(|entries| entries.get_mut(sample)) {
                entry.time = Some(delay);
            }
        })
    }

    /// `summary()`: the entries with their share of the total time.
    pub fn summary(&self) -> String {
        let entries = self.base.entries.as_ref().map(Vec::as_slice).unwrap_or_default();
        let total_time = entries.iter().filter_map(|entry| entry.time).sum::<f64>().max(1.0);
        let mut sql_entries = String::new();
        for entry in entries {
            let time = entry.time.unwrap_or(0.0);
            let stars = "*".repeat(((time / total_time) * 100.0) as usize);
            let full_query = entry.full_query.as_deref().unwrap_or("");
            sql_entries.push_str(&format!("\n{}'\n'{}  {}'\n'{}", "-".repeat(100), time, stars, full_query));
        }
        format!("{}{}", self.base.summary(self.name()), sql_entries)
    }
}

// ---------------------------------------------------------------------------
// PeriodicCollector
// ---------------------------------------------------------------------------

static COLLECTOR_ID_SEQ: AtomicUsize = AtomicUsize::new(0);

/// `_BasePeriodicCollector` + `PeriodicCollector`: record execution frames
/// asynchronously at most every `interval` seconds (`name`:
/// `traces_async`).
///
/// The Python version spawns a thread calling `self.add()` in a loop; the
/// frame capture of `add` is a `todo!()` here, so the sampler thread is not
/// spawned (`start` only registers the interval) and entries are produced by
/// the caller calling [`PeriodicCollector::add`] — e.g. from `force_hook`.
#[derive(Debug)]
pub struct PeriodicCollector {
    pub base: CollectorBase,
    /// `frame_interval`: time to wait in seconds between two samples.
    pub frame_interval: f64,
    end_time: Option<f64>,
    stop_event: Arc<AtomicBool>,
    /// `$_frame_key`: `$__PeriodicCollectorId_{n}` marker stored in the
    /// frame locals to deduplicate identical frames (read by the todo'd add)
    #[allow(dead_code)]
    frame_key: String,
    last_frame_id: i64,
    last_time: f64,
    /// read by the todo'd add when the profiler params ask for it
    #[allow(dead_code)]
    memory_profile: bool,
}

const MIN_INTERVAL: f64 = 0.0001;
const MAX_INTERVAL: f64 = 5.0;
const DEFAULT_INTERVAL: f64 = 0.001;

impl PeriodicCollector {
    /// `__init__(interval=None)`.
    pub fn new(interval: Option<f64>) -> Self {
        let frame_interval = interval.filter(|i| *i != 0.0).unwrap_or(DEFAULT_INTERVAL);
        let id = COLLECTOR_ID_SEQ.fetch_add(1, Ordering::Relaxed);
        PeriodicCollector {
            base: CollectorBase::new(),
            frame_interval,
            end_time: Some(real_time()),
            stop_event: Arc::new(AtomicBool::new(false)),
            frame_key: format!("$__PeriodicCollectorId_{id}"),
            last_frame_id: 0,
            last_time: 0.0,
            memory_profile: false,
        }
    }

    /// the class `name` / `_store` attribute
    pub fn name(&self) -> Option<&'static str> {
        Some("traces_async")
    }

    /// `start`: read the `{name}_interval` parameter, clamp it, register
    /// `self.add` on the thread's `profile_hooks` and start the sampler
    /// thread. Without thread attributes and without the frame capture, only
    /// the interval part is effective here.
    pub fn start(&mut self, profiler_params: &Object) {
        if let Some(interval) = profiler_params.get("traces_async_interval").and_then(Value::as_f64) {
            self.frame_interval = interval.clamp(MIN_INTERVAL, MAX_INTERVAL);
        }
        self.end_time = None;
        // init_thread.profile_hooks.append(self.add) and the thread start:
        // no thread attributes, and the capture point of `add` is a todo!()
    }

    /// `run`: the sampler loop (`while self._end_time is None: add();
    /// sleep()`); it needs `&mut self` from another thread and the frame
    /// capture of `add`.
    pub fn run(&self) {
        todo!("TODO(port): profiler.py:228 the sampler thread needs the frame capture of add — no Python frames in Rust")
    }

    /// `sleep`: wait `frame_interval` seconds (or until stopped); used by the
    /// todo'd `run` loop.
    #[allow(dead_code)]
    fn sleep(&self) {
        std::thread::sleep(std::time::Duration::from_secs_f64(self.frame_interval));
    }

    /// `stop`: set the end time, wake the thread, append the final end frame
    /// and unregister the hook.
    pub fn stop(&mut self) {
        self.end_time = Some(real_time());
        self.stop_event.store(true, Ordering::Relaxed);
        // add the final end frame
        self.base.push_entry(Entry { start: real_time(), ..Default::default() });
        // the thread join and the profile_hooks removal have no equivalent
        // (no sampler thread and no thread attributes)
    }

    /// `PeriodicCollector.add(entry=None, frame=None, check_limit=True)`.
    pub fn add(&mut self, entry: Option<Entry>, frame: Option<LiveFrame>, shared: &mut ProfilerShared, check_limit: bool) -> Option<Entry> {
        let now = real_time();
        let last_frame_id = self.last_frame_id;
        if last_frame_id != 0 {
            let duration = now - self.last_time;
            if duration > self.frame_interval * 10.0 {
                // The profiler has unexpectedly slept for more than 10 frame
                // intervals (a C call without releasing the GIL in Python):
                // the duration of the call is attributed to the last frame.
                if let Some(entries) = self.base.entries.as_mut() {
                    if let Some(last) = entries.last_mut() {
                        last.stack.push(CapturedFrame {
                            filename: "profiling".to_string(),
                            lineno: 0,
                            name: format!("⚠ Profiler freezed for {duration} s"),
                            line: String::new(),
                        });
                    }
                }
            }
        }
        self.last_time = now;

        let _ = (entry, frame, shared, check_limit);
        todo!("TODO(port): profiler.py:278 uses get_current_frame and frame.f_locals — no Python frames in Rust")
    }
}

// ---------------------------------------------------------------------------
// QwebTracker and QwebCollector
// ---------------------------------------------------------------------------

/// A qweb hook registered by a `QwebCollector`:
/// `(event, sql_log_count, kwargs)`.
pub type QwebHook<'a> = Box<dyn FnMut(&str, i64, &Object) + 'a>;

/// `QwebTracker`: follow the rendering of one qweb view.
///
/// The Python constructor reads `profiler_params` and `qweb_hooks` from the
/// current thread; here they are constructor parameters.
pub struct QwebTracker<'a> {
    execution_context_enabled: bool,
    /// the hooks fire from the constructor, which is a `todo!()` (cr.sql_log_count)
    #[allow(dead_code)]
    qweb_hooks: Vec<QwebHook<'a>>,
    context_stack: Vec<ExecutionContext>,
    #[allow(dead_code)]
    cr: Cursor,
    #[allow(dead_code)]
    view_id: i64,
}

impl<'a> QwebTracker<'a> {
    /// `__init__(view_id, arch, cr)` — the `render` event is sent to the
    /// hooks, with the cursor's `sql_log_count` (not available on
    /// `odoo::sql_db::Cursor`: `todo!()`).
    pub fn new(view_id: i64, arch: &str, cr: Cursor, execution_context_enabled: bool, qweb_hooks: Vec<QwebHook<'a>>) -> Self {
        let _ = arch; // the render hooks receive it, in the todo!() below
        let mut tracker = QwebTracker { execution_context_enabled, qweb_hooks, context_stack: Vec::new(), cr, view_id };
        // Python: for hook in self.qweb_hooks:
        //             hook('render', self.cr.sql_log_count, view_id=view_id, arch=arch)
        let _ = &mut tracker;
        todo!("TODO(port): profiler.py:300 reads cr.sql_log_count — not on odoo::sql_db::Cursor")
    }

    /// `enter_directive(directive, attrib, xpath)`.
    pub fn enter_directive(&mut self, directive: &str, attrib: &Object, xpath: &str) {
        if self.execution_context_enabled {
            let mut directive_info: Object = Object::new();
            let key = format!("t-{directive}");
            if let Some(value) = attrib.get(&key) {
                directive_info.insert(key.clone(), Value::from(value.py_repr()));
            }
            if directive == "set" {
                for key in ["t-value", "t-valuef"] {
                    if let Some(value) = attrib.get(key) {
                        directive_info.insert(key.to_string(), Value::from(value.py_repr()));
                    }
                }
                for (key, value) in attrib {
                    if key.starts_with("t-set-") || key.starts_with("t-setf-") {
                        directive_info.insert(key.clone(), Value::from(value.py_repr()));
                    }
                }
            } else if directive == "foreach" {
                if let Some(value) = attrib.get("t-as") {
                    directive_info.insert("t-as".to_string(), Value::from(value.py_repr()));
                }
            } else if directive == "groups" && attrib.contains_key("groups") && !directive_info.contains_key("t-groups") {
                if let Some(value) = attrib.get("groups") {
                    directive_info.insert("t-groups".to_string(), Value::from(value.py_repr()));
                }
            } else if directive == "att" {
                for (key, value) in attrib {
                    if key.starts_with("t-att-") || key.starts_with("t-attf-") {
                        directive_info.insert(key.clone(), Value::from(value.py_repr()));
                    }
                }
            } else if directive == "options" {
                for (key, value) in attrib {
                    if key.starts_with("t-options-") {
                        directive_info.insert(key.clone(), Value::from(value.py_repr()));
                    }
                }
            } else if !attrib.contains_key(&key) {
                directive_info.insert(key, Value::Null);
            }

            let mut context = ExecutionContext::new(directive_info);
            context.context.insert("xpath".to_string(), Value::from(xpath));
            // Python: execution_context.__enter__() — needs stack_size()
            // Python: for hook in self.qweb_hooks: hook('enter', self.cr.sql_log_count, ...)
            todo!("TODO(port): profiler.py:333 uses ExecutionContext.enter (stack_size) and cr.sql_log_count — unavailable in Rust")
        }
    }

    /// `leave_directive(directive, attrib, xpath)`.
    pub fn leave_directive(&mut self, directive: &str, attrib: &Object, xpath: &str) {
        if self.execution_context_enabled {
            // self.context_stack.pop().__exit__()
            if let Some(mut context) = self.context_stack.pop() {
                context.exit();
            }
        }
        // Python: for hook in self.qweb_hooks: hook('leave', self.cr.sql_log_count, ...)
        let _ = (directive, attrib, xpath);
        todo!("TODO(port): profiler.py:344 reads cr.sql_log_count — not on odoo::sql_db::Cursor")
    }
}

/// `ExecutionContext`: add some context on the thread at the current call
/// stack level; used by Speedscope to add a level to the stack.
#[derive(Debug, Clone, Default)]
pub struct ExecutionContext {
    pub context: Object,
    previous_context: Option<Vec<(usize, Object)>>,
}

impl ExecutionContext {
    /// `__init__(**context)`.
    pub fn new(context: Object) -> Self {
        ExecutionContext { context, previous_context: None }
    }

    /// `__enter__`: push `(stack_size(), context)` on the thread's
    /// `exec_context`.
    pub fn enter(&mut self) {
        let level = stack_size();
        EXEC_CONTEXT.with(|current| {
            let mut previous = current.borrow().clone();
            self.previous_context = Some(previous.clone());
            previous.push((level, self.context.clone()));
            *current.borrow_mut() = previous;
        });
    }

    /// `__exit__`: restore the previous context.
    pub fn exit(&mut self) {
        let previous = self.previous_context.take().unwrap_or_default();
        EXEC_CONTEXT.with(|current| *current.borrow_mut() = previous);
    }
}

/// `QwebCollector`: record the qweb execution with the directive trace
/// (`name`: `qweb`).
#[derive(Debug, Default)]
pub struct QwebCollector {
    pub base: CollectorBase,
    /// `(event, kwargs, sql_log_count, real_time())`
    pub events: Vec<(String, Object, i64, f64)>,
}

impl QwebCollector {
    /// the class `name` / `_store` attribute
    pub fn name(&self) -> Option<&'static str> {
        Some("qweb")
    }

    /// `__init__`'s inner hook: append `(event, kwargs, sql_log_count,
    /// real_time())` to the events. The caller keeps the closure alive while
    /// it is registered (the thread `qweb_hooks` do not exist in Rust).
    pub fn hook(&mut self) -> impl FnMut(&str, i64, &Object) + '_ {
        |event, sql_log_count, kwargs| {
            self.events.push((event.to_string(), kwargs.clone(), sql_log_count, real_time()));
        }
    }

    /// `start`: register `self.hook` on the thread's `qweb_hooks` (no thread
    /// attributes in Rust: the caller stores [`QwebCollector::hook`] itself).
    pub fn start(&mut self) {}

    /// `stop`.
    pub fn stop(&mut self) {}

    /// `_get_directive_profiling_name(directive, attrib)`. A missing
    /// `t-foreach`/`t-as` (a `KeyError` in Python) renders as `None`.
    pub fn get_directive_profiling_name(&self, directive: &str, attrib: &Object) -> String {
        let repr = |key: &str| attrib.get(key).map(Value::py_repr).unwrap_or_else(|| "None".to_string());
        let mut expr = String::new();
        if directive == "set" {
            if attrib.contains_key("t-set") {
                expr = format!("t-set={}", repr("t-set"));
                if attrib.contains_key("t-value") {
                    expr += &format!(" t-value={}", repr("t-value"));
                }
                if attrib.contains_key("t-valuef") {
                    expr += &format!(" t-valuef={}", repr("t-valuef"));
                }
            }
            for key in attrib.keys() {
                if key.starts_with("t-set-") || key.starts_with("t-setf-") {
                    if !expr.is_empty() {
                        expr += " ";
                    }
                    expr += &format!("{key}={}", repr(key));
                }
            }
        } else if directive == "foreach" {
            expr = format!("t-foreach={} t-as={}", repr("t-foreach"), repr("t-as"));
        } else if directive == "options" {
            if attrib.get("t-options").is_some_and(Value::is_truthy) {
                expr = format!("t-options={}", repr("t-options"));
            }
            for key in attrib.keys() {
                if key.starts_with("t-options-") {
                    expr = format!("{expr}  {key}={}", repr(key));
                }
            }
        } else if directive == "att" {
            for key in attrib.keys() {
                if key == "t-att" || key.starts_with("t-att-") || key.starts_with("t-attf-") {
                    if !expr.is_empty() {
                        expr += " ";
                    }
                    expr += &format!("{key}={}", repr(key));
                }
            }
        } else if attrib.contains_key(&format!("t-{directive}")) {
            expr = format!("t-{directive}={}", repr(&format!("t-{directive}")));
        } else {
            expr = format!("t-{directive}");
        }
        expr
    }

    /// `post_process()`: accumulate the elapsed time and the query count per
    /// directive, then record the results entry.
    pub fn post_process(&mut self, _filecache: &mut FileCache) {
        let mut last_event_query: Option<i64> = None;
        let mut last_event_time: Option<f64> = None;
        let mut stack: Vec<Object> = Vec::new();
        let mut results: Vec<Json> = Vec::new();
        let mut archs: Map<String, Json> = Map::new();
        for (event, kwargs, sql_count, time) in &self.events {
            if event == "render" {
                if let Some(view_id) = kwargs.get("view_id") {
                    archs.insert(view_id.to_string(), kwargs.get("arch").cloned().map(|a| a.to_json()).unwrap_or(Json::Null));
                }
                continue;
            }

            // update the active directive with the elapsed time and queries
            if let Some(top) = stack.last_mut() {
                if let (Some(last_time), Some(last_query)) = (last_event_time, last_event_query) {
                    let delay = top.float("delay").unwrap_or(0.0) + time - last_time;
                    top.insert("delay".to_string(), Value::from(delay));
                    let queries = top.int("query").unwrap_or(0) + sql_count - last_query;
                    top.insert("query".to_string(), Value::from(queries));
                }
            }
            last_event_time = Some(*time);
            last_event_query = Some(*sql_count);

            let directive = self.get_directive_profiling_name(kwargs.str("directive").unwrap_or_default(), kwargs);
            if !directive.is_empty() {
                if event == "enter" {
                    let data = vals! {
                        "view_id": kwargs.get("view_id").cloned().unwrap_or(Value::Null),
                        "xpath": kwargs.get("xpath").cloned().unwrap_or(Value::Null),
                        "directive": directive,
                        "delay": 0.0,
                        "query": 0,
                    };
                    results.push(Value::from(data.clone()).to_json());
                    stack.push(data);
                } else {
                    debug_assert_eq!(event, "leave");
                    stack.pop();
                }
            }
        }

        let _ = (results, archs);
        // self.add({'results': {'archs': archs, 'data': results}},
        // check_limit=False) — the entry has no captured stack, so the frame
        // capture of Collector.add applies:
        todo!("TODO(port): profiler.py:440 Collector.add captures the current frame — no Python frames in Rust")
        // (then super().post_process() fills the file lines)
    }
}

// ---------------------------------------------------------------------------
// Collector registry and Profiler
// ---------------------------------------------------------------------------

/// The collectors of a profiler; the Python `Collector._registry` maps the
/// symbolic names (and the class names) to the classes, `Collector.make(name)`
/// instantiates one.
#[derive(Debug)]
pub enum CollectorKind {
    /// `SQLCollector` (`'sql'`)
    Sql(SQLCollector),
    /// `PeriodicCollector` (`'traces_async'`)
    Periodic(PeriodicCollector),
    /// `QwebCollector` (`'qweb'`)
    Qweb(QwebCollector),
}

impl CollectorKind {
    /// `Collector.make(name)`: instantiate a collector corresponding to the
    /// given name.
    pub fn make(name: &str) -> Option<CollectorKind> {
        match name {
            "sql" | "SQLCollector" => Some(CollectorKind::Sql(SQLCollector::default())),
            "traces_async" | "PeriodicCollector" => Some(CollectorKind::Periodic(PeriodicCollector::new(None))),
            "qweb" | "QwebCollector" => Some(CollectorKind::Qweb(QwebCollector::default())),
            _ => None,
        }
    }

    /// the class `name` attribute
    pub fn name(&self) -> Option<&'static str> {
        match self {
            CollectorKind::Sql(collector) => collector.name(),
            CollectorKind::Periodic(collector) => collector.name(),
            CollectorKind::Qweb(collector) => collector.name(),
        }
    }

    /// the `_store` attribute (equal to `name` for every collector)
    pub fn store(&self) -> Option<&'static str> {
        self.name()
    }

    pub fn base(&self) -> &CollectorBase {
        match self {
            CollectorKind::Sql(collector) => &collector.base,
            CollectorKind::Periodic(collector) => &collector.base,
            CollectorKind::Qweb(collector) => &collector.base,
        }
    }

    pub fn base_mut(&mut self) -> &mut CollectorBase {
        match self {
            CollectorKind::Sql(collector) => &mut collector.base,
            CollectorKind::Periodic(collector) => &mut collector.base,
            CollectorKind::Qweb(collector) => &mut collector.base,
        }
    }

    /// `Collector.start()`.
    pub fn start(&mut self, profiler_params: &Object) {
        match self {
            CollectorKind::Sql(collector) => collector.start(),
            CollectorKind::Periodic(collector) => collector.start(profiler_params),
            CollectorKind::Qweb(collector) => collector.start(),
        }
    }

    /// `Collector.stop()`.
    pub fn stop(&mut self) {
        match self {
            CollectorKind::Sql(collector) => collector.stop(),
            CollectorKind::Periodic(collector) => collector.stop(),
            CollectorKind::Qweb(collector) => collector.stop(),
        }
    }

    /// `Collector.summary()`.
    pub fn summary(&self) -> String {
        match self {
            CollectorKind::Sql(collector) => collector.summary(),
            CollectorKind::Periodic(collector) => collector.base.summary(collector.name()),
            CollectorKind::Qweb(collector) => collector.base.summary(collector.name()),
        }
    }
}

/// Context manager to use to start the recording of some execution; saves
/// sql and async stack traces by default (`class Profiler`).
///
/// The state fields are written by the constructor and read by `start`/`end`
/// (which are `todo!()`), so dead-code is allowed on the struct.
///
/// The Python `db=...` auto-detection reads the thread's `dbname`; here `db`
/// is `Some(database)` to save the profile or `None` to not save it.
#[allow(dead_code)]
#[derive(Debug, Default)]
pub struct Profiler {
    start_time: f64,
    duration: f64,
    start_cpu_time: f64,
    cpu_duration: f64,
    pub profile_session: String,
    pub description: Option<String>,
    disable_gc: bool,
    filecache: FileCache,
    pub params: Object,
    profile_id: Option<i64>,
    pub log: bool,
    pub sub_profilers: Vec<Profiler>,
    entry_count_limit: usize,
    time_limit: f64,
    done: bool,
    memory_profile: bool,
    counter: usize,
    pub db: Option<String>,
    pub collectors: Vec<CollectorKind>,
}

impl Profiler {
    /// `__init__(collectors=None, db=..., profile_session=None,
    /// description=None, disable_gc=False, params=None, log=False)`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        collectors: Option<Vec<CollectorKind>>,
        db: Option<String>,
        profile_session: Option<String>,
        description: Option<String>,
        disable_gc: bool,
        params: Option<Object>,
        log: bool,
    ) -> Self {
        let params = params.unwrap_or_default();
        let entry_count_limit = params.get("entry_count_limit").and_then(Value::as_i64).unwrap_or(0).max(0) as usize;
        let time_limit = params.get("time_limit").and_then(Value::as_f64).unwrap_or(0.0).max(0.0);
        let memory_profile = params.get("memory_profile").is_some_and(Value::is_truthy);
        let collectors = collectors.unwrap_or_else(|| {
            // the default collectors: 'sql' and 'traces_async'
            ["sql", "traces_async"].iter().filter_map(|name| CollectorKind::make(name)).collect()
        });
        Profiler {
            start_time: 0.0,
            duration: 0.0,
            start_cpu_time: 0.0,
            cpu_duration: 0.0,
            profile_session: profile_session.unwrap_or_else(|| make_session("")),
            description,
            disable_gc,
            filecache: FileCache::new(),
            params,
            profile_id: None,
            log,
            sub_profilers: Vec::new(),
            entry_count_limit,
            time_limit,
            done: false,
            memory_profile,
            counter: 0,
            db,
            collectors,
        }
    }

    /// `__enter__`: capture the init frame and stack trace of the thread,
    /// set the description, and start the collectors.
    pub fn start(&mut self) -> &mut Self {
        todo!("TODO(port): profiler.py:525 uses get_current_frame/_get_stack_trace and thread attributes — no Python frames in Rust")
    }

    /// `__exit__`.
    pub fn end(&mut self) {
        todo!("TODO(port): profiler.py:559 stops the collectors and saves into ir_profile via db_connect/tools.sql — depends on the captured stacks")
    }

    /// `_get_cm_proxy(context_manager=None)` / `Nested`.
    pub fn _get_cm_proxy(self) -> Nested {
        Nested::new(self)
    }

    /// `_add_file_lines(stack)`: fill in the source line of every frame from
    /// the `filecache` (reading the files with `tools.file_open`).
    pub fn _add_file_lines(&mut self, stack: &mut [CapturedFrame]) {
        for frame in stack.iter_mut() {
            if frame.line != "" || frame.lineno == 0 {
                continue;
            }
            let filelines = file_lines(&mut self.filecache, &frame.filename);
            if let Some(filelines) = filelines {
                if let Some(line) = filelines.get(frame.lineno as usize - 1) {
                    frame.line = line.clone();
                }
            }
        }
    }

    /// `entry_count()`: the total number of entries collected in this
    /// profiler.
    pub fn entry_count(&mut self) -> usize {
        self.collectors.iter_mut().map(|collector| collector.base_mut().entries().len()).sum()
    }

    /// `format_path(path)`: format a path for this profiler, uniquifying it
    /// between executions with the `{time}`, `{len}` and `{desc}` fields.
    pub fn format_path(&mut self, path: &str) -> String {
        static NON_ALNUM_RE: Lazy<Regex> = Lazy::new(|| Regex::new("[^0-9a-zA-Z-]+").unwrap());
        path.replace("{time}", &Local::now().format("%Y%m%d-%H%M%S").to_string())
            .replace("{len}", &self.entry_count().to_string())
            .replace(
                "{desc}",
                &NON_ALNUM_RE
                    .replace_all(self.description.as_deref().unwrap_or(""), "_")
                    .into_owned(),
            )
    }

    /// `json()`: a json version of this profiler, to write profiling entries
    /// into a file.
    pub fn json(&mut self) -> String {
        let mut collectors = Map::new();
        for collector in &self.collectors {
            collectors.insert(
                collector.name().map(str::to_string).unwrap_or_else(|| "null".to_string()),
                Json::from(
                    collector
                        .base()
                        .entries
                        .as_ref()
                        .map(|entries| entries.iter().map(entry_to_json).collect::<Vec<Json>>()),
                ),
            );
        }
        let value = Json::Object({
            let mut out = Map::new();
            out.insert("name".to_string(), Json::from(self.description.clone().unwrap_or_default()));
            out.insert("session".to_string(), Json::from(self.profile_session.clone()));
            out.insert(
                "create_date".to_string(),
                Json::from(Local::now().format("%Y%m%d-%H%M%S").to_string()),
            );
            out.insert(
                "init_stack_trace".to_string(),
                Json::from(_format_stack(&[])),
            );
            out.insert("duration".to_string(), Json::from(self.duration));
            out.insert("collectors".to_string(), Json::from(collectors));
            out
        });
        // json.dumps(..., indent=4)
        let mut buffer = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);
        value.serialize(&mut serializer).unwrap_or_else(|e| unreachable!("in-memory serialization failed: {e}"));
        String::from_utf8(buffer).unwrap_or_default()
    }

    /// `summary()`.
    pub fn summary(&self) -> String {
        let mut result = String::new();
        for profiler in std::iter::once(self).chain(self.sub_profilers.iter()) {
            for collector in &profiler.collectors {
                result.push_str(&format!("\n{}\n{}", profiler.description.as_deref().unwrap_or(""), collector.summary()));
            }
        }
        result
    }
}

/// The JSON form of one entry (`json.dumps(collector.entries)` in Python):
/// the Python dict keys with their values.
fn entry_to_json(entry: &Entry) -> Json {
    Json::Object({
        let mut out = Map::new();
        out.insert("start".to_string(), Json::from(entry.start));
        if let Some(time) = entry.time {
            out.insert("time".to_string(), Json::from(time));
        }
        out.insert(
            "stack".to_string(),
            Json::from(entry.stack.iter().map(_format_stack_frame).collect::<Vec<Json>>()),
        );
        if let Some(exec_context) = &entry.exec_context {
            out.insert(
                "exec_context".to_string(),
                Json::from(
                    exec_context
                        .iter()
                        .map(|(level, context)| {
                            Json::Array(vec![Json::from(*level as i64), Value::from(context.clone()).to_json()])
                        })
                        .collect::<Vec<Json>>(),
                ),
            );
        }
        if let Some(query) = &entry.query {
            out.insert("query".to_string(), Json::from(query.clone()));
        }
        if let Some(full_query) = &entry.full_query {
            out.insert("full_query".to_string(), Json::from(full_query.clone()));
        }
        if let Some(memory) = entry.memory {
            out.insert("memory".to_string(), Json::from(memory));
        }
        if let Some(results) = &entry.results {
            out.insert("results".to_string(), results.clone());
        }
        out
    })
}

/// One frame as a JSON list (`_format_stack`).
fn _format_stack_frame(frame: &CapturedFrame) -> Json {
    Json::from(vec![
        Json::from(frame.filename.clone()),
        Json::from(frame.lineno),
        Json::from(frame.name.clone()),
        Json::from(frame.line.clone()),
    ])
}

/// `Nested`: utility to nest another context manager inside a profiler.
///
/// The profiler should only be called directly in the `with`, without
/// nesting it with ExitStack, otherwise the retrieval of the `init_frame`
/// may be incorrect. There is no context-manager protocol in Rust: the
/// nested manager is run by the caller between [`Nested::enter`] and
/// [`Nested::exit`] (the Python `context_manager` argument is dropped).
pub struct Nested {
    profiler: Profiler,
}

impl Nested {
    /// `Nested(profiler, context_manager=None)`.
    pub fn new(profiler: Profiler) -> Self {
        Nested { profiler }
    }

    /// `__enter__`: start the profiler, then enter the nested manager.
    pub fn enter(&mut self) {
        self.profiler.start();
    }

    /// `__exit__`: exit the nested manager, then the profiler.
    pub fn exit(&mut self) {
        self.profiler.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn make_session_format() {
        let session = make_session("my test");
        // "YYYY-MM-DD HH:MM:SS my test"
        let re = Regex::new(r"^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2} my test$").unwrap();
        assert!(re.is_match(&session), "{session}");
    }

    #[test]
    fn format_stack_shape() {
        let frames = vec![
            CapturedFrame {
                filename: "/server.py".to_string(),
                lineno: 10,
                name: "run".to_string(),
                line: "    run()\n".to_string(),
            },
            CapturedFrame { filename: "/sql.py".to_string(), lineno: 20, name: "execute".to_string(), line: "".to_string() },
        ];
        let json = _format_stack(&frames);
        assert_eq!(json.len(), 2);
        let first = json[0].as_array().unwrap();
        assert_eq!(first[0], Json::from("/server.py"));
        assert_eq!(first[1], Json::from(10));
        assert_eq!(first[2], Json::from("run"));
        assert_eq!(first[3], Json::from("    run()\n"));
    }

    #[test]
    fn sql_collector_hook_records_queries() {
        let mut collector = SQLCollector::default();
        {
            let mut update = collector
                .hook("SELECT * FROM res_partner WHERE id = %s", &[Value::from(3i64)], 10.0, 0.5)
                .unwrap();
            // update_sample sets the final duration
            update(0.75);
        }
        let entries = collector.base.entries.as_ref().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].query.as_deref(), Some("SELECT * FROM res_partner WHERE id = %s"));
        assert_eq!(entries[0].full_query.as_deref(), Some("SELECT * FROM res_partner WHERE id = 3"));
        assert_eq!(entries[0].start, 10.0);
        assert_eq!(entries[0].time, Some(0.75));
        // the summary shows the query share
        let summary = collector.summary();
        assert!(summary.contains("========== sql =========="), "{summary}");
        assert!(summary.contains(" Entries: 1"), "{summary}");
        assert!(summary.contains("SELECT * FROM res_partner WHERE id = 3"), "{summary}");
    }

    #[test]
    fn collector_make_registry() {
        assert!(matches!(CollectorKind::make("sql"), Some(CollectorKind::Sql(_))));
        assert!(matches!(CollectorKind::make("SQLCollector"), Some(CollectorKind::Sql(_))));
        assert!(matches!(CollectorKind::make("traces_async"), Some(CollectorKind::Periodic(_))));
        assert!(matches!(CollectorKind::make("qweb"), Some(CollectorKind::Qweb(_))));
        assert!(CollectorKind::make("unknown").is_none());
        assert_eq!(CollectorKind::make("sql").unwrap().name(), Some("sql"));
        assert_eq!(CollectorKind::make("qweb").unwrap().store(), Some("qweb"));
    }

    #[test]
    fn profiler_new_defaults() {
        let profiler = Profiler::new(None, None, None, Some("test".to_string()), false, None, false);
        // the default collectors are 'sql' and 'traces_async'
        assert_eq!(profiler.collectors.len(), 2);
        assert_eq!(profiler.collectors[0].name(), Some("sql"));
        assert_eq!(profiler.collectors[1].name(), Some("traces_async"));
        assert_eq!(profiler.db, None);
        assert_eq!(profiler.params, Object::new());
        assert!(!profiler.profile_session.is_empty());
        assert_eq!(profiler.entry_count_limit, 0);
        assert_eq!(profiler.time_limit, 0.0);

        // params are read
        let mut params = Object::new();
        params.insert("entry_count_limit".to_string(), Value::from(100i64));
        params.insert("time_limit".to_string(), Value::from(2.5));
        params.insert("memory_profile".to_string(), Value::from(true));
        let profiler = Profiler::new(None, Some("db".to_string()), Some("session".to_string()), None, true, Some(params), true);
        assert_eq!(profiler.entry_count_limit, 100);
        assert_eq!(profiler.time_limit, 2.5);
        assert!(profiler.memory_profile);
        assert!(profiler.disable_gc);
        assert_eq!(profiler.db.as_deref(), Some("db"));
        assert_eq!(profiler.profile_session, "session");
        assert_eq!(profiler.description, None);

        // unknown collector names are skipped (the Python logs an error)
        let collectors: Vec<_> = ["sql", "nope"].iter().filter_map(|name| CollectorKind::make(name)).collect();
        assert_eq!(collectors.len(), 1);
    }

    #[test]
    fn directive_profiling_names() {
        let collector = QwebCollector::default();
        let mut attrib = Object::new();
        attrib.insert("t-set".to_string(), Value::from("x"));
        attrib.insert("t-valuef".to_string(), Value::from("'x'"));
        assert_eq!(collector.get_directive_profiling_name("set", &attrib), "t-set='x' t-valuef=\"'x'\"");

        let mut attrib = Object::new();
        attrib.insert("t-foreach".to_string(), Value::from("pages"));
        attrib.insert("t-as".to_string(), Value::from("page"));
        assert_eq!(collector.get_directive_profiling_name("foreach", &attrib), "t-foreach='pages' t-as='page'");

        let mut attrib = Object::new();
        attrib.insert("t-att-src".to_string(), Value::from("url"));
        assert_eq!(collector.get_directive_profiling_name("att", &attrib), "t-att-src='url'");

        let mut attrib = Object::new();
        attrib.insert("t-if".to_string(), Value::from("cond"));
        assert_eq!(collector.get_directive_profiling_name("if", &attrib), "t-if='cond'");

        let attrib = Object::new();
        assert_eq!(collector.get_directive_profiling_name("if", &attrib), "t-if");

        let mut attrib = Object::new();
        attrib.insert("t-options-widget".to_string(), Value::from("'date'"));
        // Python repr("'date'") uses double quotes (the string contains ')
        assert_eq!(collector.get_directive_profiling_name("options", &attrib), "  t-options-widget=\"'date'\"");
    }

    #[test]
    fn qweb_collector_hook_records_events() {
        let mut collector = QwebCollector::default();
        {
            let mut hook = collector.hook();
            let mut kwargs = Object::new();
            kwargs.insert("view_id".to_string(), Value::from(7i64));
            kwargs.insert("xpath".to_string(), Value::from("/div"));
            kwargs.insert("directive".to_string(), Value::from("set"));
            hook("enter", 3, &kwargs);
            hook("leave", 5, &kwargs);
        }
        assert_eq!(collector.events.len(), 2);
        assert_eq!(collector.events[0].0, "enter");
        assert_eq!(collector.events[0].2, 3);
        assert_eq!(collector.events[1].0, "leave");
        assert_eq!(collector.events[1].2, 5);
        assert!(collector.events[1].3 >= collector.events[0].3);
    }

    #[test]
    fn periodic_collector_limits_and_stop() {
        let collector = PeriodicCollector::new(None);
        assert_eq!(collector.frame_interval, DEFAULT_INTERVAL);
        let mut collector = PeriodicCollector::new(Some(1.0));
        assert_eq!(collector.frame_interval, 1.0);
        // the interval parameter is clamped
        let mut params = Object::new();
        params.insert("traces_async_interval".to_string(), Value::from(100.0));
        collector.start(&params);
        assert_eq!(collector.frame_interval, MAX_INTERVAL);
        // stop appends the final end frame
        collector.stop();
        let entries = collector.base.entries.as_ref().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].stack.is_empty());
        assert!(collector.end_time.is_some());
        assert!(collector.stop_event.load(Ordering::Relaxed));
    }

    #[test]
    fn add_file_lines_reads_sources() {
        // _add_file_lines / post_process fill the source lines through
        // tools.file_open(filename, filter_ext=('.py',))
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("profiler_fixture.py"), "first line\nsecond line\n").unwrap();
        use std::sync::Mutex;
        static CONFIG_LOCK: Mutex<()> = Mutex::new(());
        let _guard = CONFIG_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let previous = odoo::config::config().addons_path.clone();
        odoo::config::update_config(|c| {
            c.addons_path = vec![tmp.path().to_string_lossy().to_string()]
        });

        let mut profiler = Profiler::new(None, None, None, None, false, None, false);
        let mut stack = vec![
            CapturedFrame {
                filename: "profiler_fixture.py".to_string(),
                lineno: 2,
                name: "f".to_string(),
                line: String::new(),
            },
            // already-filled lines are kept
            CapturedFrame {
                filename: "profiler_fixture.py".to_string(),
                lineno: 1,
                name: "g".to_string(),
                line: "kept".to_string(),
            },
            // no lineno: nothing to look up
            CapturedFrame {
                filename: "<unknown>".to_string(),
                lineno: 0,
                name: "h".to_string(),
                line: String::new(),
            },
        ];
        profiler._add_file_lines(&mut stack);
        // `readlines()` keeps the line terminators
        assert_eq!(stack[0].line, "second line\n");
        assert_eq!(stack[1].line, "kept");
        assert_eq!(stack[2].line, "");
        // the filecache remembers the read file
        assert!(profiler.filecache.contains_key("profiler_fixture.py"));
        // files that cannot be opened (wrong extension, not under addons_path)
        // cache `None` and leave the line empty
        let mut stack = vec![CapturedFrame {
            filename: "profiler_fixture.txt".to_string(),
            lineno: 1,
            name: "f".to_string(),
            line: String::new(),
        }];
        profiler._add_file_lines(&mut stack);
        assert_eq!(stack[0].line, "");
        assert_eq!(profiler.filecache.get("profiler_fixture.txt"), Some(&None));

        // Collector.post_process fills the entries with the given filecache
        let mut collector = SQLCollector::default();
        collector.base.push_entry(Entry {
            stack: vec![CapturedFrame {
                filename: "profiler_fixture.py".to_string(),
                lineno: 1,
                name: "run".to_string(),
                line: String::new(),
            }],
            ..Default::default()
        });
        let mut filecache = FileCache::new();
        collector.base.post_process(&mut filecache);
        let entries = collector.base.entries.as_ref().unwrap();
        assert_eq!(entries[0].stack[0].line, "first line\n");
        assert!(filecache.contains_key("profiler_fixture.py"));

        odoo::config::update_config(|c| c.addons_path = previous);
    }
}
