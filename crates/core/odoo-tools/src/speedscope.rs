//! Port of `odoo/tools/speedscope.py` (unit: tools-g).
//!
//! Builds the JSON consumed by https://speedscope.app from the entries the
//! profiler's collectors produce (`Speedscope`).
//!
//! The Python code receives plain dicts from `profiler.py`; here the entries
//! are typed ([`ProfileEntry`] with [`CapturedFrame`] stacks, the 4-tuples
//! `(filename, lineno, name, source line)` the profiler captures) and
//! converted to [`Frame`]s (the 3-tuples `(name, file, line)` speedscope
//! knows) exactly like `Speedscope.convert_stack` does. The `line` field
//! keeps Python's mixed shapes (`''`, an int or `None`), so it is a
//! [`serde_json::Value`].

use indexmap::IndexMap;
use serde_json::{Map, Value as Json};

use odoo::prelude::*;

/// The switches threaded through `add_output` / `process` / `add_default`
/// (the `**params` of the Python signature).
#[derive(Debug, Clone)]
pub struct SpeedscopeParams {
    /// `complete`: display the complete stack (init stack trace on top).
    pub complete: bool,
    /// `use_context`: use the execution context frames added by
    /// `ExecutionContext`.
    pub use_context: bool,
    /// `constant_time`: hide temporality (useful to compare query counts).
    pub constant_time: bool,
    /// `continuous`: (process) assume time flows between entries.
    pub continuous: bool,
    /// `hide_gaps`: (process) hide the gaps between entries.
    pub hide_gaps: bool,
    /// `aggregate_sql`: (process) drop the file part of the sql frames.
    pub aggregate_sql: bool,
    /// `add_default`: one combined profile of all the keys.
    pub combined_profile: bool,
    /// `add_default`: one "no gap" profile per sql key.
    pub sql_no_gap_profile: bool,
    /// `add_default`: one "density" profile per sql key.
    pub sql_density_profile: bool,
    /// `add_default`: one frames profile per key.
    pub frames_profile: bool,
}

impl Default for SpeedscopeParams {
    fn default() -> Self {
        SpeedscopeParams {
            complete: true,
            use_context: true,
            constant_time: false,
            continuous: true,
            hide_gaps: false,
            aggregate_sql: false,
            combined_profile: false,
            sql_no_gap_profile: false,
            sql_density_profile: false,
            frames_profile: false,
        }
    }
}

/// A captured stack frame, the Python 4-tuple
/// `(filename, lineno, name, source line)` produced by the profiler.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct CapturedFrame {
    pub filename: String,
    pub lineno: i64,
    pub name: String,
    pub line: String,
}

/// One profiling entry as the collectors produce it: a Python `dict` with the
/// keys `start`, `stack` and optionally `time`, `query`/`full_query`,
/// `memory` and `exec_context`.
#[derive(Debug, Clone, Default)]
pub struct ProfileEntry {
    pub start: f64,
    pub time: Option<f64>,
    pub stack: Vec<CapturedFrame>,
    pub query: Option<String>,
    pub full_query: Option<String>,
    pub memory: Option<i64>,
    /// An iterable of `(level, context)` pairs ordered by level
    /// (`threading.current_thread().exec_context`).
    pub exec_context: Option<Vec<(usize, Object)>>,
}

/// A converted frame, the Python 3-tuple `(name, file, line)`. `line` is
/// `''`, an int or `None`, kept as JSON exactly like Python's `json.dumps`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Frame {
    pub name: String,
    pub file: String,
    pub line: Json,
}

#[cfg(test)]
impl Frame {
    fn blank(name: String) -> Frame {
        Frame { name, file: String::new(), line: Json::from("") }
    }
}

/// The caller frame held between two `convert_stack` steps: either an
/// original 4-tuple (its `len() == 4` matters in the Python code) or an
/// already-converted 3-tuple (which never contributes line/number, so its
/// payload is not needed here).
#[derive(Debug, Clone)]
enum CallerFrame {
    Original(CapturedFrame),
    Converted,
}

/// `shortener = reprlib.Repr(); shortener.maxstring = 150; shorten =
/// shortener.repr`: Python `repr` of the string, truncated to 150 characters
/// (the truncation slices the *quoted* string, like `reprlib.repr_str`).
/// Public for `ir.profile.query._compute_query_preview`
/// (base/models/ir_profile_query.py:34), which shortens the query text.
pub fn shorten(s: &str) -> String {
    let quoted = py_repr_str(s);
    if quoted.chars().count() <= 150 {
        return quoted;
    }
    let i: usize = (150 - 3) / 2; // 73
    let j: usize = 150 - 3 - i; // 74
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let shortened: String = chars[..i].iter().chain(chars[n - j..].iter()).collect();
    let mut quoted = py_repr_str(&shortened);
    if i < n && j < n && shortened.ends_with('\\') {
        // escape the backslash
        quoted.pop();
        quoted.push('\\');
    }
    let quoted: Vec<char> = quoted.chars().collect();
    format!("{}...{}", quoted[..i].iter().collect::<String>(), quoted[quoted.len() - j..].iter().collect::<String>())
}

/// Python `repr()` of a string (`reprlib` uses `ascii()`: single quotes when
/// possible, backslash escapes, non-ASCII escaped as `\uXXXX`).
pub(crate) fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c == '\u{7f}' => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) > 0x7e => match c as u32 {
                v @ 0x80..=0xFFFF => out.push_str(&format!("\\u{v:04x}")),
                v => out.push_str(&format!("\\U{v:08x}")),
            },
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Builds the speedscope JSON from the profiler entries (`class Speedscope`).
#[derive(Debug)]
pub struct Speedscope {
    /// The init stack trace, converted to [`Frame`]s.
    init_stack_trace: Vec<Frame>,
    init_stack_trace_level: usize,
    init_caller_frame: Option<CallerFrame>,
    caller_frame: Option<CallerFrame>,
    profiles_raw: IndexMap<String, Vec<RawEntry>>,
    name: String,
    frames_indexes: IndexMap<Frame, usize>,
    frame_count: usize,
    profiles: Vec<Json>,
}

/// One entry of `profiles_raw`: the Python entry `dict` after `add` has
/// converted its stack in place (and appended the sql frame when the entry
/// carries a query).
#[derive(Debug, Clone)]
struct RawEntry {
    start: f64,
    time: Option<f64>,
    stack: Vec<Frame>,
    /// whether the entry has a `query` key (`'query' in entry`)
    has_query: bool,
    memory: Option<i64>,
    exec_context: Option<Vec<(usize, Object)>>,
}

impl Speedscope {
    /// `__init__(name='Speedscope', init_stack_trace=None)`.
    pub fn new(name: &str, init_stack_trace: &[CapturedFrame]) -> Speedscope {
        let mut speedscope = Speedscope {
            init_stack_trace: Vec::new(),
            init_stack_trace_level: init_stack_trace.len(),
            init_caller_frame: None,
            caller_frame: None,
            profiles_raw: IndexMap::new(),
            name: name.to_string(),
            frames_indexes: IndexMap::new(),
            frame_count: 0,
            profiles: Vec::new(),
        };
        speedscope.init_stack_trace = speedscope.convert_stack(init_stack_trace);
        if !init_stack_trace.is_empty() {
            // `self.init_caller_frame = self.init_stack_trace[-1]`: an
            // already-converted 3-tuple, which `convert_stack` ignores
            speedscope.init_caller_frame = Some(CallerFrame::Converted);
        }
        speedscope
    }

    /// `add(key, profile)`: convert the stacks of every entry and remember the
    /// profile under `key`.
    pub fn add(&mut self, key: &str, profile: Vec<ProfileEntry>) {
        let mut raw = Vec::with_capacity(profile.len());
        for entry in profile {
            self.caller_frame = self.init_caller_frame.clone();
            let mut stack = self.convert_stack(&entry.stack);
            if let Some(query) = &entry.query {
                let full_query = entry.full_query.clone().unwrap_or_default();
                stack.push(Frame {
                    name: format!("sql({})", shorten(query)),
                    file: full_query,
                    line: Json::Null,
                });
            }
            raw.push(RawEntry {
                start: entry.start,
                time: entry.time,
                stack,
                has_query: entry.query.is_some(),
                memory: entry.memory,
                exec_context: entry.exec_context,
            });
        }
        self.profiles_raw.insert(key.to_string(), raw);
    }

    /// `convert_stack(stack)`: replace every captured frame by
    /// `(method, "called at <caller file> (<caller source line>)", <caller
    /// lineno>)`, threading the previous original frame as the caller.
    fn convert_stack(&mut self, stack: &[CapturedFrame]) -> Vec<Frame> {
        let mut converted = Vec::with_capacity(stack.len());
        for frame in stack {
            let (line, number) = match &self.caller_frame {
                Some(CallerFrame::Original(caller)) => (
                    format!("called at {} ({})", caller.filename, caller.line.trim()),
                    Json::from(caller.lineno),
                ),
                _ => (String::new(), Json::from("")),
            };
            converted.push(Frame { name: frame.name.clone(), file: line, line: number });
            self.caller_frame = Some(CallerFrame::Original(frame.clone()));
        }
        converted
    }

    /// `add_output(names, complete=True, display_name=None, use_context=True,
    /// constant_time=False, **params)`: add a profile output to the list of
    /// profiles. `names` are the keys to combine in this output (the ones used
    /// in `add`).
    ///
    /// (The unused `context_per_name` parameter of the Python signature is
    /// not ported: the Python code never reads it.)
    pub fn add_output(&mut self, names: &[&str], display_name: Option<&str>, params: &SpeedscopeParams) {
        let mut entries: Vec<RawEntry> = Vec::new();
        let display_name = display_name.map(str::to_string).unwrap_or_else(|| names.join(","));
        for name in names {
            match self.profiles_raw.get(*name) {
                Some(raw) if !raw.is_empty() => entries.extend(raw.iter().cloned()),
                _ => continue,
            }
        }
        entries.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut result = self.process(
            &entries,
            params.continuous,
            params.hide_gaps,
            params.use_context,
            params.constant_time,
            params.aggregate_sql,
        );
        if result.is_empty() {
            return;
        }
        let start = result[0]["at"].as_f64().unwrap_or(0.0);
        let end = result.last().unwrap()["at"].as_f64().unwrap_or(0.0);

        if params.complete {
            let mut start_stack: Vec<Json> = Vec::new();
            let mut end_stack: Vec<Json> = Vec::new();
            let context = if params.use_context { entries[0].exec_context.as_deref() } else { None };
            let init_stack_trace = self.init_stack_trace.clone();
            let init_stack_trace_ids = self.stack_to_ids(&init_stack_trace, context, false, 0);
            for frame_id in &init_stack_trace_ids {
                start_stack.push(json_event("O", *frame_id, Json::from(start)));
            }
            for frame_id in init_stack_trace_ids.iter().rev() {
                end_stack.push(json_event("C", *frame_id, Json::from(end)));
            }
            start_stack.append(&mut result);
            start_stack.append(&mut end_stack);
            result = start_stack;
        }

        self.profiles.push(Json::Object({
            let mut profile = Map::new();
            profile.insert("name".to_string(), Json::from(display_name));
            profile.insert("type".to_string(), Json::from("evented"));
            profile.insert(
                "unit".to_string(),
                Json::from(if params.constant_time { "entries" } else { "seconds" }),
            );
            profile.insert("startValue".to_string(), Json::from(0));
            profile.insert("endValue".to_string(), Json::from(end - start));
            profile.insert("events".to_string(), Json::from(result));
            profile
        }));
    }

    /// `add_memory_output(names, display_name=None, use_context=True,
    /// **params)`: add a memory-based sampled profile output. For each pair of
    /// consecutive entries in `names`, the diff in RSS memory is computed.
    /// Positive diffs (allocations) are attributed as a heuristic to *both*
    /// the previous and the current stack trace, since the allocation happened
    /// somewhere in the interval between the two samples.
    pub fn add_memory_output(&mut self, names: &[&str], display_name: Option<&str>, params: &SpeedscopeParams) {
        let mut entries: Vec<RawEntry> = Vec::new();
        let display_name =
            display_name.map(str::to_string).unwrap_or_else(|| format!("Memory {}", names.join(",")));
        for name in names {
            match self.profiles_raw.get(*name) {
                Some(raw) if !raw.is_empty() => entries.extend(raw.iter().cloned()),
                _ => continue,
            }
        }
        entries.sort_by(|a, b| a.start.total_cmp(&b.start));

        let mut samples: Vec<Json> = Vec::new();
        let mut weights: Vec<Json> = Vec::new();
        let mut total_weight: i64 = 0;
        let init_stack_trace = self.init_stack_trace.clone();
        let init_ids = self.stack_to_ids(&init_stack_trace, None, false, 0);

        for i in 0..entries.len().saturating_sub(1) {
            let (Some(current_mem), Some(nxt_mem)) = (entries[i].memory, entries[i + 1].memory) else {
                continue;
            };
            let diff = nxt_mem - current_mem;
            if diff <= 0 {
                continue;
            }
            let context =
                if params.use_context { entries[i].exec_context.as_deref() } else { None };
            let stack_ids = self.stack_to_ids(&entries[i].stack, context, false, self.init_stack_trace_level);
            let mut full_ids = init_ids.clone();
            full_ids.extend(stack_ids);
            if !full_ids.is_empty() {
                samples.push(Json::from(full_ids));
                weights.push(Json::from(diff));
                total_weight += diff;
            }
        }

        if samples.is_empty() {
            return;
        }

        self.profiles.push(Json::Object({
            let mut profile = Map::new();
            profile.insert("name".to_string(), Json::from(display_name));
            profile.insert("type".to_string(), Json::from("sampled"));
            profile.insert("unit".to_string(), Json::from("bytes"));
            profile.insert("startValue".to_string(), Json::from(0));
            profile.insert("endValue".to_string(), Json::from(total_weight));
            profile.insert("samples".to_string(), Json::from(samples));
            profile.insert("weights".to_string(), Json::from(weights));
            profile
        }));
    }

    /// `add_default(**params)`: the default profile outputs.
    pub fn add_default(&mut self, params: &SpeedscopeParams) {
        if self.profiles_raw.len() > 1 && params.combined_profile {
            let names: Vec<String> = self.profiles_raw.keys().cloned().collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            self.add_output(&names, Some("Combined"), params);
        }
        let keys: Vec<String> = self.profiles_raw.keys().cloned().collect();
        for key in keys {
            let profile = &self.profiles_raw[&key];
            let sql = !profile.is_empty() && profile[0].has_query;
            if sql {
                if params.sql_no_gap_profile {
                    let mut p = params.clone();
                    p.hide_gaps = true;
                    let names = vec![key.as_str()];
                    self.add_output(&names, Some(&format!("{key} (no gap)")), &p);
                }
                if params.sql_density_profile {
                    let mut p = params.clone();
                    p.continuous = false;
                    p.complete = false;
                    let names = vec![key.as_str()];
                    self.add_output(&names, Some(&format!("{key} (density)")), &p);
                }
            } else if params.frames_profile {
                let names = vec![key.as_str()];
                let display = key.clone();
                self.add_output(&names, Some(display.as_str()), params);
            }
        }
    }

    /// `make(**params)`: build the speedscope JSON (running `add_default`
    /// first when no output was added yet).
    pub fn make(&mut self, params: &SpeedscopeParams) -> Json {
        if self.profiles.is_empty() {
            let params = params.clone();
            self.add_default(&params);
        }
        Json::Object({
            let mut out = Map::new();
            out.insert("name".to_string(), Json::from(self.name.clone()));
            out.insert("activeProfileIndex".to_string(), Json::from(0));
            out.insert(
                "$schema".to_string(),
                Json::from("https://www.speedscope.app/file-format-schema.json"),
            );
            let frames: Vec<Json> = self
                .frames_indexes
                .keys()
                .map(|frame| {
                    Json::Object({
                        let mut f = Map::new();
                        f.insert("name".to_string(), Json::from(frame.name.clone()));
                        f.insert("file".to_string(), Json::from(frame.file.clone()));
                        f.insert("line".to_string(), frame.line.clone());
                        f
                    })
                })
                .collect();
            out.insert(
                "shared".to_string(),
                Json::Object({
                    let mut shared = Map::new();
                    shared.insert("frames".to_string(), Json::from(frames));
                    shared
                }),
            );
            out.insert("profiles".to_string(), Json::from(self.profiles.clone()));
            out
        })
    }

    /// `get_frame_id(frame)`: the index of the frame in `shared.frames`.
    fn get_frame_id(&mut self, frame: Frame) -> usize {
        let next = self.frame_count;
        let id = *self.frames_indexes.entry(frame).or_insert(next);
        if id == next {
            self.frame_count += 1;
        }
        id
    }

    /// `stack_to_ids(stack, context, aggregate_sql=False, stack_offset=0)`:
    /// assemble the stack and the context and return a list of ids
    /// representing this stack, adding each corresponding context at the
    /// corresponding level.
    fn stack_to_ids(
        &mut self,
        stack: &[Frame],
        context: Option<&[(usize, Object)]>,
        aggregate_sql: bool,
        stack_offset: usize,
    ) -> Vec<usize> {
        let mut stack_ids = Vec::new();
        let mut context_iter = context.unwrap_or(&[]).iter();
        let mut context_pair = context_iter.next().cloned();
        // consume the iterator until we are over stack_offset
        while let Some((level, _)) = &context_pair {
            if *level < stack_offset {
                context_pair = context_iter.next().cloned();
            } else {
                break;
            }
        }
        for (index, frame) in stack.iter().enumerate() {
            let level = stack_offset + 1 + index;
            let frame = if aggregate_sql {
                Frame { name: frame.name.clone(), file: String::new(), line: frame.line.clone() }
            } else {
                frame.clone()
            };
            while let Some((context_level, context_value)) = &context_pair {
                if *context_level == level {
                    let context_frame = Frame {
                        name: context_value
                            .iter()
                            .map(|(k, v)| format!("{k}={v}"))
                            .collect::<Vec<_>>()
                            .join(", "),
                        file: String::new(),
                        line: Json::from(""),
                    };
                    stack_ids.push(self.get_frame_id(context_frame));
                    context_pair = context_iter.next().cloned();
                } else {
                    break;
                }
            }
            stack_ids.push(self.get_frame_id(frame));
        }
        stack_ids
    }

    /// `process(entries, continuous=True, hide_gaps=False, use_context=True,
    /// constant_time=False, aggregate_sql=False, **params)`: build the events
    /// of one profile output.
    #[allow(clippy::too_many_arguments)]
    fn process(
        &mut self,
        entries: &[RawEntry],
        continuous: bool,
        hide_gaps: bool,
        use_context: bool,
        constant_time: bool,
        aggregate_sql: bool,
    ) -> Vec<Json> {
        // constant_time is mainly useful to hide temporality when focussing on
        // sql determinism
        if entries.is_empty() {
            return Vec::new();
        }
        let mut events = Vec::new();
        let mut current_stack_ids: Vec<usize> = Vec::new();
        let mut entry_end: Option<f64> = None;
        let mut previous_end: Option<f64>;
        let frames_start = entries[0].start;

        // add last closing entry if missing
        let mut entries: Vec<RawEntry> = entries.to_vec();
        let last_entry = entries.last().unwrap();
        if !last_entry.stack.is_empty() {
            entries.push(RawEntry {
                start: last_entry.start + last_entry.time.unwrap_or(0.0),
                time: None,
                stack: Vec::new(),
                has_query: false,
                memory: None,
                exec_context: None,
            });
        }

        for (index, entry) in entries.iter().enumerate() {
            let (entry_start, close_time) = if constant_time {
                let at = index as f64;
                (at, at)
            } else {
                previous_end = entry_end;
                let entry_start = if hide_gaps && previous_end.is_some_and(|v| v != 0.0) {
                    previous_end.unwrap()
                } else {
                    entry.start - frames_start
                };
                if previous_end.is_some_and(|prev| prev > entry_start) {
                    // skip entry if entry starts after another entry end
                    continue;
                }
                let close_time = match previous_end {
                    Some(prev) => entry_start.min(prev),
                    None => entry_start,
                };
                entry_end = entry.time.map(|time| entry_start + time);
                (entry_start, close_time)
            };

            let entry_stack_ids = self.stack_to_ids(
                &entry.stack,
                if use_context { entry.exec_context.as_deref() } else { None },
                aggregate_sql,
                self.init_stack_trace_level,
            );
            let level: usize = if continuous {
                let common = current_stack_ids.len().min(entry_stack_ids.len());
                let mut level = common;
                for i in 0..common {
                    if current_stack_ids[i] != entry_stack_ids[i] {
                        level = i;
                        break;
                    }
                }
                level
            } else {
                0
            };

            for frame in current_stack_ids[level..].iter().rev() {
                events.push(json_event("C", *frame, Json::from(close_time)));
            }
            for frame in entry_stack_ids[level..].iter() {
                events.push(json_event("O", *frame, Json::from(entry_start)));
            }
            current_stack_ids = entry_stack_ids;
        }

        events
    }
}

/// `{"type": type, "frame": frame, "at": at}`.
fn json_event(event_type: &str, frame: usize, at: Json) -> Json {
    Json::Object({
        let mut event = Map::new();
        event.insert("type".to_string(), Json::from(event_type));
        event.insert("frame".to_string(), Json::from(frame));
        event.insert("at".to_string(), at);
        event
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn frame(name: &str, filename: &str, lineno: i64, line: &str) -> CapturedFrame {
        CapturedFrame { filename: filename.to_string(), lineno, name: name.to_string(), line: line.to_string() }
    }

    /// Expectations computed with the Python implementation.
    #[test]
    fn shorten_matches_reprlib() {
        assert_eq!(shorten("SELECT 1"), "'SELECT 1'");
        let long = "a".repeat(200);
        // i=73, j=74: 73 chars of the quoted string + '...' + last 74 chars
        let got = shorten(&long);
        assert_eq!(got.chars().count(), 150);
        assert!(got.starts_with("'"), "{got}");
        assert!(got.contains("..."));
        assert!(got.ends_with("'"), "{got}");
        // a string with a quote: Python repr switches to double quotes
        assert_eq!(shorten("it's"), "\"it's\"");
    }

    #[test]
    fn sql_profile_events() {
        let mut speedscope = Speedscope::new("test", &[]);
        speedscope.add(
            "sql",
            vec![
                ProfileEntry {
                    start: 1.0,
                    time: Some(0.5),
                    stack: vec![
                        frame("run", "/server.py", 10, "    run()"),
                        frame("execute", "/sql_db.py", 20, "    execute()"),
                    ],
                    query: Some("SELECT 1".to_string()),
                    full_query: Some("SELECT 1".to_string()),
                    ..Default::default()
                },
                ProfileEntry {
                    start: 2.0,
                    time: Some(1.0),
                    stack: vec![frame("run", "/server.py", 10, "    run()")],
                    query: Some("SELECT 2".to_string()),
                    full_query: Some("SELECT 2".to_string()),
                    ..Default::default()
                },
            ],
        );
        speedscope.add_output(&["sql"], None, &SpeedscopeParams::default());
        assert_eq!(speedscope.profiles.len(), 1);
        let out = speedscope.make(&SpeedscopeParams::default());
        assert_eq!(out["name"], Json::from("test"));
        assert_eq!(out["activeProfileIndex"], Json::from(0));
        let profiles = out["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0]["type"], Json::from("evented"));
        assert_eq!(profiles[0]["unit"], Json::from("seconds"));
        // the expected sequence (computed with the Python code): the first
        // entry opens run, execute and the sql frame; the second entry closes
        // execute and the sql frame at its close_time then opens its own sql
        // frame; the final close entry closes the sql frame and run
        let events = profiles[0]["events"].as_array().unwrap();
        let types: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
        assert_eq!(types, vec!["O", "O", "O", "C", "C", "O", "C", "C"]);
        let frames: Vec<usize> = events.iter().map(|e| e["frame"].as_u64().unwrap() as usize).collect();
        assert_eq!(frames, vec![0, 1, 2, 2, 1, 3, 3, 0]);
        assert_eq!(profiles[0]["endValue"], json!(2.0));
        // the shared frames: run, execute, sql(SELECT 1), sql(SELECT 2)
        let shared = out["shared"]["frames"].as_array().unwrap();
        assert_eq!(shared.len(), 4);
        assert_eq!(shared[0]["name"], Json::from("run"));
        assert_eq!(shared[1]["name"], Json::from("execute"));
        assert_eq!(shared[1]["file"], Json::from("called at /server.py (run())"));
        assert_eq!(shared[1]["line"], Json::from(10));
        assert_eq!(shared[2]["name"], Json::from("sql('SELECT 1')"));
        assert_eq!(shared[2]["file"], Json::from("SELECT 1"));
        assert_eq!(shared[2]["line"], Json::Null);
        assert_eq!(shared[3]["name"], Json::from("sql('SELECT 2')"));
    }

    #[test]
    fn stack_to_ids_with_context() {
        let mut speedscope = Speedscope::new("test", &[frame("init", "/f.py", 1, "init()")]);
        let context = vec![(2, {
            let mut ctx = Object::new();
            ctx.insert("xpath".to_string(), Value::from("/div"));
            ctx
        })];
        let ids = speedscope.stack_to_ids(
            &[Frame::blank("outer".to_string()), Frame::blank("inner".to_string())],
            Some(&context),
            false,
            0,
        );
        // level 1: outer; level 2: the context frame before inner
        assert_eq!(ids.len(), 3);
        let out = speedscope.make(&SpeedscopeParams::default());
        let shared = out["shared"]["frames"].as_array().unwrap();
        // the frames in registration order: outer, the context frame, inner
        let names: Vec<&str> = shared.iter().map(|f| f["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["outer", "xpath=/div", "inner"]);
    }

    #[test]
    fn init_stack_trace_complete_output() {
        let mut speedscope =
            Speedscope::new("test", &[frame("init0", "/f.py", 1, "init0()"), frame("init1", "/g.py", 2, "init1()")]);
        assert_eq!(speedscope.init_stack_trace[0].file, "");
        assert_eq!(speedscope.init_stack_trace[0].line, Json::from(""));
        assert_eq!(speedscope.init_stack_trace[1].file, "called at /f.py (init0())");
        assert_eq!(speedscope.init_stack_trace[1].line, Json::from(1));
        speedscope.add(
            "traces",
            vec![
                ProfileEntry { start: 0.0, time: Some(1.0), stack: vec![frame("work", "/h.py", 5, "work()")], ..Default::default() },
                ProfileEntry { start: 1.0, time: None, stack: vec![], ..Default::default() },
            ],
        );
        let params = SpeedscopeParams::default();
        speedscope.add_output(&["traces"], None, &params);
        let out = speedscope.make(&params);
        let events = out["profiles"][0]["events"].as_array().unwrap();
        let types: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
        // the init stack opens (init0, init1), then the work frame opens, the
        // close entry closes it, and the init stack closes in reverse
        assert_eq!(types, vec!["O", "O", "O", "C", "C", "C"]);
        let frames: Vec<usize> = events.iter().map(|e| e["frame"].as_u64().unwrap() as usize).collect();
        assert_eq!(frames, vec![1, 2, 0, 0, 2, 1]);
    }
}
