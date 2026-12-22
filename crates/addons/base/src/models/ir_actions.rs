//! Port of `odoo/addons/base/models/ir_actions.py` lines 29-543 and
//! 1401-1515 (unit base-ir-actions): the base action model
//! (`IrActionsActions`) and its `act_window` / `act_window.view` /
//! `act_window_close` / `act_url` / `act_client` subclasses, the
//! server-action history model and its wizard, the configuration wizards
//! (`IrActionsTodo`), plus the helpers of the file (`LoggerProxy`,
//! `VIEW_TYPES`, `WEBHOOK_SAMPLE_VALUES`, `ServerActionWithWarningsError`).
//!
//! Submodules, one per topic (the Python file is too large for one Rust
//! file):
//! - [`actions`] -- `IrActionsActions` (Python lines 54-240)
//! - [`act_window`] -- `IrActionsAct_Window` (Python lines 243-377)
//! - [`act_misc`] -- `IrActionsAct_WindowView` / `IrActionsAct_Window_Close` /
//!   `IrActionsAct_Url` (Python lines 390-440)
//! - [`server_history`] -- `ServerActionHistoryWizard` /
//!   `IrActionsServerHistory` (Python lines 443-518)
//! - [`todo`] -- `IrActionsTodo` / `IrActionsClient` (Python lines 1401-1515)
//!
//! `IrActionsServer` (Python lines 546-1398) is ported by unit
//! base-ir-actions-server, including the fields of its class definition.

use std::sync::{Arc, OnceLock};

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::SelectionSpec;
use odoo_orm::prelude::*;
use regex::Regex;

// Explicit `#[path]` so the submodules resolve the same way both in the real
// crate (`src/models.rs` → `src/models/ir_actions.rs`) and in the unit scratch
// crate, which loads this file through `#[path = ".../ir_actions.rs"]`.
#[path = "ir_actions/act_misc.rs"]
mod act_misc;
#[path = "ir_actions/act_window.rs"]
mod act_window;
#[path = "ir_actions/actions.rs"]
mod actions;
#[path = "ir_actions/server_history.rs"]
mod server_history;
#[path = "ir_actions/todo.rs"]
mod todo;

// ---------------------------------------------------------------------------
// `LoggerProxy` (ir_actions.py:29): proxy of the `_logger` element, exposed to
// the code of server actions executed with `safe_eval`. The port logs through
// `odoo::netsvc::Logger` (the `logging.getLogger(name)` stand-in), with the
// child logger name `_logger.getChild("server_action_safe_eval")`.
// ---------------------------------------------------------------------------

/// The `_server_action_logger` of the Python module (ir_actions.py:26).
const SERVER_ACTION_LOGGER_NAME: &str = "odoo.addons.base.models.ir_actions.server_action_safe_eval";

pub struct LoggerProxy;

impl LoggerProxy {
    fn logger() -> odoo::netsvc::Logger {
        odoo::netsvc::Logger::new(SERVER_ACTION_LOGGER_NAME)
    }

    /// `LoggerProxy.log(level, message, *args, stack_info=False, exc_info=False)`.
    pub fn log(level: i32, message: &str, args: &[Value]) {
        Self::logger().log(level, format_log_message(message, args));
    }

    /// `LoggerProxy.info(message, *args, stack_info=False, exc_info=False)`.
    pub fn info(message: &str, args: &[Value]) {
        Self::logger().info(format_log_message(message, args));
    }

    /// `LoggerProxy.warning(message, *args, stack_info=False, exc_info=False)`.
    pub fn warning(message: &str, args: &[Value]) {
        Self::logger().warning(format_log_message(message, args));
    }

    /// `LoggerProxy.error(message, *args, stack_info=False, exc_info=False)`.
    pub fn error(message: &str, args: &[Value]) {
        Self::logger().error(format_log_message(message, args));
    }

    /// `LoggerProxy.exception(message, *args, stack_info=False, exc_info=True)`.
    /// Python appends the current traceback (`exc_info=True`); the `log` crate
    /// has no traceback channel, so the message is logged at ERROR as is.
    pub fn exception(message: &str, args: &[Value]) {
        Self::logger().error(format_log_message(message, args));
    }
}

/// Python logging's lazy `message % args` formatting (`LogRecord.getMessage`),
/// applied eagerly: `%s`/`%d`/`%i` by `str()`, `%r` by `repr()`, `%f` by the
/// float format, `%%` as a literal percent. Like Python logging, the message
/// is only formatted when args are given (`if self.args: msg = msg % args`).
fn format_log_message(message: &str, args: &[Value]) -> String {
    if args.is_empty() {
        return message.to_string();
    }
    let mut out = String::with_capacity(message.len());
    let mut arg_index = 0usize;
    let mut chars = message.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some('s') | Some('d') | Some('i') => {
                let arg = args.get(arg_index);
                arg_index += 1;
                out.push_str(&arg.map(Value::to_string).unwrap_or_default());
            }
            Some('r') => {
                let arg = args.get(arg_index);
                arg_index += 1;
                out.push_str(&arg.map(Value::py_repr).unwrap_or_default());
            }
            Some('f') => {
                let arg = args.get(arg_index);
                arg_index += 1;
                let text = match arg.and_then(Value::to_f64) {
                    Some(x) => format!("{x:.6}"),
                    None => String::new(),
                };
                out.push_str(&text);
            }
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Module constants (ir_actions.py:380, 521).
// ---------------------------------------------------------------------------

/// `VIEW_TYPES` (ir_actions.py:380).
pub(crate) const VIEW_TYPES: &[(&str, &str)] = &[
    ("list", "List"),
    ("form", "Form"),
    ("graph", "Graph"),
    ("pivot", "Pivot"),
    ("calendar", "Calendar"),
    ("kanban", "Kanban"),
];

/// `WEBHOOK_SAMPLE_VALUES` (ir_actions.py:521): the sample value of each field
/// type, the `None` key last (the sample used when the type is unknown).
pub fn webhook_sample_values() -> Vec<(Option<&'static str>, Value)> {
    vec![
        (Some("integer"), v!(42)),
        (Some("float"), v!(42.42)),
        (Some("monetary"), v!(42.42)),
        (Some("char"), v!("Hello World")),
        (Some("text"), v!("Hello World")),
        (Some("html"), v!("<p>Hello World</p>")),
        (Some("boolean"), v!(true)),
        (Some("selection"), v!("option1")),
        (Some("date"), v!("2020-01-01")),
        (Some("datetime"), v!("2020-01-01 00:00:00")),
        (Some("binary"), v!("<base64_data>")),
        (Some("many2one"), v!(47)),
        (Some("many2many"), v!([42, 47])),
        (Some("one2many"), v!([42, 47])),
        (Some("reference"), v!("res.partner,42")),
        (None, v!("some_data")),
    ]
}

/// `WEBHOOK_SAMPLE_VALUES[field.ttype]` (ir_actions.py:958): the sample value
/// of a field type; the unknown types fall back on the `None` entry.
pub fn webhook_sample_value(field_type: Option<&str>) -> Value {
    match field_type {
        Some("integer") => v!(42),
        Some("float") | Some("monetary") => v!(42.42),
        Some("char") | Some("text") => v!("Hello World"),
        Some("html") => v!("<p>Hello World</p>"),
        Some("boolean") => v!(true),
        Some("selection") => v!("option1"),
        Some("date") => v!("2020-01-01"),
        Some("datetime") => v!("2020-01-01 00:00:00"),
        Some("binary") => v!("<base64_data>"),
        Some("many2one") => v!(47),
        Some("many2many") | Some("one2many") => v!([42, 47]),
        Some("reference") => v!("res.partner,42"),
        // the `None` key of the Python dict
        _ => v!("some_data"),
    }
}

/// `ServerActionWithWarningsError` (ir_actions.py:541): the exception raised
/// when a server action that has warnings is run. The port has one error type,
/// so the subclass is a `UserError` constructor (its handlers, Python
/// `except UserError` included, behave the same).
pub fn server_action_with_warnings_error(message: impl Into<String>) -> OdooError {
    OdooError::user(message)
}

// ---------------------------------------------------------------------------
// Pure helpers of the constraints, factored out of the record methods so the
// validation logic can be tested without a database.
// ---------------------------------------------------------------------------

static PATH_RE: OnceLock<Regex> = OnceLock::new();

/// The checks of `_check_path` (ir_actions.py:83) that do not need the
/// database: the message of the first violated rule, `None` when `path` is
/// valid. The cross-table uniqueness check stays in the constraint method.
fn path_check_error(path: &str) -> Option<String> {
    // Python: re.fullmatch(r'[a-z][a-z0-9_-]*', path)
    let re = PATH_RE.get_or_init(|| Regex::new(r"^[a-z][a-z0-9_-]*$").unwrap());
    if !re.is_match(path) {
        return Some("The path should contain only lowercase alphanumeric characters, underscore, and dash, and it should start with a letter.".to_string());
    }
    if path.starts_with("m-") {
        return Some("'m-' is a reserved prefix.".to_string());
    }
    if path.starts_with("action-") {
        return Some("'action-' is a reserved prefix.".to_string());
    }
    if path == "new" {
        return Some("'new' is reserved, and can not be used as path.".to_string());
    }
    None
}

/// Python `repr()` of a list of strings, used in the `_check_view_mode`
/// messages (`'%s' % modes`).
fn py_list_of_str_repr(modes: &[&str]) -> String {
    let items: Vec<String> = modes.iter().map(|m| format!("'{}'", m)).collect();
    format!("[{}]", items.join(", "))
}

/// The checks of `_check_view_mode` (ir_actions.py:283): the message of the
/// first violated rule, `None` when `view_mode` is valid.
fn view_mode_check_error(view_mode: &str) -> Option<String> {
    let modes: Vec<&str> = view_mode.split(',').collect();
    let mut seen = std::collections::HashSet::new();
    if modes.iter().any(|mode| !seen.insert(*mode)) {
        return Some(format!(
            "The modes in view_mode must not be duplicated: {}",
            py_list_of_str_repr(&modes),
        ));
    }
    if modes.contains(&" ") {
        return Some(format!(
            "No spaces allowed in view_mode: \"{}\"",
            py_list_of_str_repr(&modes)
        ));
    }
    None
}

/// The list computation of `_compute_views` (ir_actions.py:269-280), without
/// the record access: `view_rows` holds the `(view_id, view_mode)` of every
/// `view_ids` row, `view_mode` the comma-separated modes of the action, and
/// `view_id` the `(id, type)` of the reference view when it is set (`None`
/// where Python saw the falsy values of an empty many2one).
fn compute_views_list(view_rows: &[(Value, Value)], view_mode: &str, view_id: Option<&(Value, Value)>) -> Value {
    // views = [(view.view_id.id, view.view_mode) for view in act.view_ids]
    let mut views: Vec<Value> = view_rows
        .iter()
        .map(|(id, mode)| Value::Array(vec![id.clone(), mode.clone()]))
        .collect();
    // got_modes = [view.view_mode for view in act.view_ids]
    let got_modes: Vec<Value> = view_rows.iter().map(|(_, mode)| mode.clone()).collect();
    // all_modes = act.view_mode.split(',')
    // missing_modes = [mode for mode in all_modes if mode not in got_modes]
    let mut missing_modes: Vec<String> = view_mode
        .split(',')
        .map(str::to_string)
        .filter(|mode| !got_modes.iter().any(|got| got.py_eq(&Value::from(mode.as_str()))))
        .collect();
    if !missing_modes.is_empty() {
        if let Some((id, view_type)) = view_id {
            if missing_modes.iter().any(|mode| Value::from(mode.as_str()).py_eq(view_type)) {
                // reorder missing modes to put view_id first if present
                let type_str = view_type.to_string();
                missing_modes.retain(|mode| mode != &type_str);
                views.push(Value::Array(vec![id.clone(), view_type.clone()]));
            }
        }
        views.extend(
            missing_modes
                .iter()
                .map(|mode| Value::Array(vec![Value::Bool(false), Value::from(mode.as_str())])),
        );
    }
    Value::Array(views)
}

/// The ids of `self`, as a `Value::Array` (Python `self.ids` in a domain).
fn ids_value(recs: &Records) -> Value {
    Value::from_vec(recs.ids().iter().filter_map(Id::as_i64))
}

/// `[('field', 'in', self.ids)]`, as a domain `Value`.
fn in_ids_domain(field: &str, recs: &Records) -> Value {
    Value::Array(vec![Value::Array(vec![Value::from(field), v!("in"), ids_value(recs)])])
}

/// Merge the base readable fields (Python `super()._get_readable_fields()`,
/// a `set`) with the extra fields of a subclass; the base order is kept, the
/// extras appended in their Python set-literal order.
fn union_readable_fields(base: Value, extra: &[&'static str]) -> Value {
    let mut fields = match base {
        Value::Array(items) => items,
        _ => Vec::new(),
    };
    for name in extra {
        if !fields.iter().any(|field| field.as_str() == Some(*name)) {
            fields.push(Value::from(*name));
        }
    }
    Value::Array(fields)
}

fn static_selection(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(pairs.iter().map(|(value, label)| (value.to_string(), label.to_string())).collect())
}

/// The base readable fields, as the `Value` the methods return.
fn actions_readable_fields_value() -> Value {
    Value::from_vec(ACTIONS_READABLE_FIELDS.iter().copied())
}

// ---------------------------------------------------------------------------
// The readable fields of `_get_readable_fields` (the Python methods return
// sets; the port keeps them as ordered lists).
// ---------------------------------------------------------------------------

/// The base set of `_get_readable_fields` (ir_actions.py:236).
pub const ACTIONS_READABLE_FIELDS: &[&str] = &[
    "binding_model_id",
    "binding_type",
    "binding_view_types",
    "display_name",
    "help",
    "id",
    "name",
    "type",
    "xml_id",
    "path",
];

/// The extras of `IrActionsAct_Window._get_readable_fields` (ir_actions.py:360).
pub const ACT_WINDOW_READABLE_FIELDS: &[&'static str] = &[
    "context",
    "cache",
    "mobile_view_mode",
    "domain",
    "filter",
    "group_ids",
    "limit",
    "res_id",
    "res_model",
    "search_view_id",
    "target",
    "view_id",
    "view_mode",
    "views",
    "embedded_action_ids",
    // this is used by frontend, with the document layout wizard before send and print
    "close_on_report_download",
];

/// The extras of `IrActionsAct_Window_Close._get_readable_fields`
/// (ir_actions.py:417): 'effect' and 'infos' are not real fields of
/// `ir.actions.act_window_close` but they are used to display the rainbowman
/// ('effect') and waited by the action_service ('infos').
pub const ACT_WINDOW_CLOSE_READABLE_FIELDS: &[&'static str] = &["effect", "infos"];

/// The extras of `IrActionsAct_Url._get_readable_fields` (ir_actions.py:438).
pub const ACT_URL_READABLE_FIELDS: &[&'static str] = &["target", "url", "close"];

/// The extras of `IrActionsClient._get_readable_fields` (ir_actions.py:1513).
pub const CLIENT_READABLE_FIELDS: &[&'static str] = &["context", "params", "res_model", "tag", "target"];

// ---------------------------------------------------------------------------
// The classes of this unit file, for `models::all()`. `IrActionsServer`
// (Python lines 546-1398) is registered by unit base-ir-actions-server.
// ---------------------------------------------------------------------------

/// The model classes of this file, in the order of the Python file.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(actions::IrActionsActions),
        Arc::new(act_window::IrActionsActWindow),
        Arc::new(act_misc::IrActionsActWindowView),
        Arc::new(act_misc::IrActionsActWindowClose),
        Arc::new(act_misc::IrActionsActUrl),
        Arc::new(server_history::ServerActionHistoryWizard),
        Arc::new(server_history::IrActionsServerHistory),
        Arc::new(todo::IrActionsTodo),
        Arc::new(todo::IrActionsClient),
    ]
}

// ---------------------------------------------------------------------------
// Tests: the pure logic of the file -- the validations, the views computation,
// the constant tables and the readable-field sets. The tests that exercise
// records need PostgreSQL and stay unported (see the status file).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    // -- LoggerProxy message formatting ------------------------------------

    #[test]
    fn test_format_log_message() {
        // the shape of test_00_server_action in base/tests/test_ir_actions.py
        assert_eq!(
            format_log_message("This is a %s %s %s", &[v!("test"), v!("log"), v!(3)]),
            "This is a test log 3",
        );
        // `%%` is a literal percent -- but Python logging only formats when
        // args are given (`if self.args: msg = msg % self.args`)
        assert_eq!(format_log_message("100%% sure", &[]), "100%% sure");
        assert_eq!(format_log_message("100%% sure %s", &[v!(true)]), "100% sure True");
        // no args: the message as is
        assert_eq!(format_log_message("plain message", &[]), "plain message");
        // %r uses the Python repr
        assert_eq!(format_log_message("value %r", &[v!("x")]), "value 'x'");
        // no args means no formatting at all (Python logging: `if self.args`):
        // the specifiers stay as written
        assert_eq!(format_log_message("a %s b", &[]), "a %s b");
    }

    // -- _check_path --------------------------------------------------------

    #[test]
    fn test_path_check_error() {
        assert_eq!(path_check_error("my-page_1"), None);
        assert_eq!(path_check_error("a"), None);
        assert_eq!(path_check_error("abz09"), None);
        // must start with a letter, lowercase alphanumerics/underscore/dash only
        assert_eq!(
            path_check_error("My-Page"),
            Some("The path should contain only lowercase alphanumeric characters, underscore, and dash, and it should start with a letter.".to_string()),
        );
        assert_eq!(
            path_check_error("1abc"),
            Some("The path should contain only lowercase alphanumeric characters, underscore, and dash, and it should start with a letter.".to_string()),
        );
        assert_eq!(
            path_check_error("a b"),
            Some("The path should contain only lowercase alphanumeric characters, underscore, and dash, and it should start with a letter.".to_string()),
        );
        // fullmatch: a trailing newline is not part of the path
        assert!(path_check_error("abc\n").is_some());
        // reserved prefixes and the reserved word
        assert_eq!(path_check_error("m-foo"), Some("'m-' is a reserved prefix.".to_string()));
        assert_eq!(
            path_check_error("action-foo"),
            Some("'action-' is a reserved prefix.".to_string()),
        );
        assert_eq!(
            path_check_error("new"),
            Some("'new' is reserved, and can not be used as path.".to_string()),
        );
    }

    // -- _check_view_mode ---------------------------------------------------

    #[test]
    fn test_view_mode_check_error() {
        assert_eq!(view_mode_check_error("list,form"), None);
        assert_eq!(view_mode_check_error("kanban"), None);
        // duplicated modes: '%s' of the Python list
        assert_eq!(
            view_mode_check_error("list,list,form"),
            Some("The modes in view_mode must not be duplicated: ['list', 'list', 'form']".to_string()),
        );
        // a space as a mode value ('list, ,form' splits to ['list', ' ', 'form'])
        assert_eq!(
            view_mode_check_error("list, ,form"),
            Some("No spaces allowed in view_mode: \"['list', ' ', 'form']\"".to_string()),
        );
    }

    // -- _compute_views -----------------------------------------------------

    #[test]
    fn test_compute_views_list() {
        // the view_ids cover every mode of view_mode
        let view_rows = vec![
            (Value::Int(1), v!("list")),
            (Value::Int(2), v!("form")),
        ];
        assert_eq!(
            compute_views_list(&view_rows, "list,form", None),
            v!([v!([1, "list"]), v!([2, "form"])]),
        );
        // missing modes are appended as (False, mode)
        let view_rows = vec![(Value::Int(1), v!("list"))];
        assert_eq!(
            compute_views_list(&view_rows, "list,form", None),
            v!([v!([1, "list"]), v!([false, "form"])]),
        );
        // the reference view, when its type is among the missing modes, is
        // reordered first and removed from the missing modes
        let view_rows = vec![(Value::Int(1), v!("kanban"))];
        let view_id = Some((Value::Int(5), v!("form")));
        assert_eq!(
            compute_views_list(&view_rows, "list,form", view_id.as_ref()),
            v!([v!([1, "kanban"]), v!([5, "form"]), v!([false, "list"])]),
        );
        // a reference view whose type is already covered does not reorder
        let view_rows = vec![(Value::Int(1), v!("list")), (Value::Int(2), v!("form"))];
        let view_id = Some((Value::Int(9), v!("form")));
        assert_eq!(
            compute_views_list(&view_rows, "list,form", view_id.as_ref()),
            v!([v!([1, "list"]), v!([2, "form"])]),
        );
    }

    // -- WEBHOOK_SAMPLE_VALUES ----------------------------------------------

    #[test]
    fn test_webhook_sample_values() {
        // the table of ir_actions.py:521, in order, with its None key last
        let keys: Vec<Option<&str>> = webhook_sample_values().iter().map(|(key, _)| *key).collect();
        assert_eq!(
            keys,
            vec![
                Some("integer"),
                Some("float"),
                Some("monetary"),
                Some("char"),
                Some("text"),
                Some("html"),
                Some("boolean"),
                Some("selection"),
                Some("date"),
                Some("datetime"),
                Some("binary"),
                Some("many2one"),
                Some("many2many"),
                Some("one2many"),
                Some("reference"),
                None,
            ],
        );
        assert_eq!(webhook_sample_value(Some("integer")), v!(42));
        assert_eq!(webhook_sample_value(Some("float")), v!(42.42));
        assert_eq!(webhook_sample_value(Some("monetary")), v!(42.42));
        assert_eq!(webhook_sample_value(Some("char")), v!("Hello World"));
        assert_eq!(webhook_sample_value(Some("text")), v!("Hello World"));
        assert_eq!(webhook_sample_value(Some("html")), v!("<p>Hello World</p>"));
        assert_eq!(webhook_sample_value(Some("boolean")), v!(true));
        assert_eq!(webhook_sample_value(Some("selection")), v!("option1"));
        assert_eq!(webhook_sample_value(Some("date")), v!("2020-01-01"));
        assert_eq!(webhook_sample_value(Some("datetime")), v!("2020-01-01 00:00:00"));
        assert_eq!(webhook_sample_value(Some("binary")), v!("<base64_data>"));
        assert_eq!(webhook_sample_value(Some("many2one")), v!(47));
        assert_eq!(webhook_sample_value(Some("many2many")), v!([42, 47]));
        assert_eq!(webhook_sample_value(Some("one2many")), v!([42, 47]));
        assert_eq!(webhook_sample_value(Some("reference")), v!("res.partner,42"));
        // the None key and the fallback of unknown types (ir_actions.py:958)
        assert_eq!(webhook_sample_value(None), v!("some_data"));
    }

    // -- _get_readable_fields ------------------------------------------------

    #[test]
    fn test_readable_fields_sets() {
        let as_set = |value: Value| -> HashSet<String> {
            value
                .as_slice()
                .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default()
        };
        // the base set of ir_actions.py:236
        let base = as_set(actions_readable_fields_value());
        assert_eq!(
            base,
            ["binding_model_id", "binding_type", "binding_view_types", "display_name", "help", "id", "name", "type", "xml_id", "path"]
                .iter()
                .map(|s| s.to_string())
                .collect::<HashSet<_>>(),
        );
        // act_window (ir_actions.py:360): the base set plus the extras
        let act_window = as_set(union_readable_fields(actions_readable_fields_value(), ACT_WINDOW_READABLE_FIELDS));
        assert!(base.is_subset(&act_window));
        for name in [
            "context", "cache", "mobile_view_mode", "domain", "filter", "group_ids", "limit", "res_id",
            "res_model", "search_view_id", "target", "view_id", "view_mode", "views", "embedded_action_ids",
            "close_on_report_download",
        ] {
            assert!(act_window.contains(name), "{name}");
        }
        assert_eq!(act_window.len(), base.len() + ACT_WINDOW_READABLE_FIELDS.len());
        // act_window_close (ir_actions.py:417)
        let close = as_set(union_readable_fields(actions_readable_fields_value(), ACT_WINDOW_CLOSE_READABLE_FIELDS));
        assert!(close.contains("effect") && close.contains("infos"));
        // act_url (ir_actions.py:438)
        let url = as_set(union_readable_fields(actions_readable_fields_value(), ACT_URL_READABLE_FIELDS));
        assert!(url.contains("target") && url.contains("url") && url.contains("close"));
        // act_client (ir_actions.py:1513)
        let client = as_set(union_readable_fields(actions_readable_fields_value(), CLIENT_READABLE_FIELDS));
        for name in ["context", "params", "res_model", "tag", "target"] {
            assert!(client.contains(name), "{name}");
        }
    }

    // -- the model descriptions ----------------------------------------------

    /// The defs of this unit, in the order of the Python file, with the
    /// `_name` / `_description` / `_table` / `_order` / `_rec_name` of each
    /// class.
    #[test]
    fn test_defs_shape() {
        let defs = defs();
        assert_eq!(defs.len(), 9);
        let expected: Vec<(&str, &str, Option<&str>, Option<&str>, Option<&str>, bool, bool)> = vec![
            // name, description, table, order, rec_name, transient, inherits ir.actions.actions
            ("ir.actions.actions", "Action", Some("ir_actions"), Some("name, id"), None, false, false),
            ("ir.actions.act_window", "Action Window", Some("ir_act_window"), Some("name, id"), None, false, true),
            (
                "ir.actions.act_window.view",
                "Action Window View",
                Some("ir_act_window_view"),
                Some("sequence,id"),
                Some("view_id"),
                false,
                false,
            ),
            (
                "ir.actions.act_window_close",
                "Action Window Close",
                Some("ir_actions"),
                None,
                None,
                false,
                true,
            ),
            ("ir.actions.act_url", "Action URL", Some("ir_act_url"), Some("name, id"), None, false, true),
            (
                "server.action.history.wizard",
                "Server Action History Wizard",
                None,
                None,
                None,
                true,
                false,
            ),
            (
                "ir.actions.server.history",
                "Server Action History",
                None,
                Some("create_date desc, id desc"),
                None,
                false,
                false,
            ),
            ("ir.actions.todo", "Configuration Wizard", None, Some("sequence, id"), Some("action_id"), false, false),
            ("ir.actions.client", "Client Action", Some("ir_act_client"), Some("name, id"), None, false, true),
        ];
        for (def, (name, description, table, order, rec_name, transient, inherits_actions)) in
            defs.iter().zip(expected.iter())
        {
            let meta = def.meta();
            assert_eq!(meta.name.as_deref(), Some(*name));
            assert_eq!(meta.description.as_deref(), Some(*description));
            assert_eq!(meta.table.as_deref(), *table);
            assert_eq!(meta.order.as_deref(), *order);
            assert_eq!(meta.rec_name.as_deref(), *rec_name);
            assert_eq!(meta.transient, *transient);
            assert_eq!(meta.inherit, if *inherits_actions {
                vec!["ir.actions.actions".to_string()]
            } else {
                Vec::new()
            });
            assert_eq!(def.module(), "base");
        }
        // the path constraint of ir.actions.actions (ir_actions.py:62)
        let actions_meta = defs[0].meta();
        assert_eq!(actions_meta.sql_constraints.len(), 1);
        assert_eq!(
            actions_meta.sql_constraints[0],
            SqlConstraint::new(
                "_path_unique",
                "unique(path)",
                "Path to show in the URL must be unique! Please choose another one.",
            ),
        );
    }

    /// The fields of each class, in the order of the Python file.
    #[test]
    fn test_defs_fields() {
        let defs = defs();
        let field_names = |def: &Arc<dyn ModelDef>| -> Vec<String> {
            def.fields().iter().map(|field| field.name.clone()).collect()
        };
        assert_eq!(
            field_names(&defs[0]),
            vec![
                "name", "type", "xml_id", "path", "help", "explanation", "binding_model_id",
                "binding_type", "binding_view_types",
            ],
        );
        assert_eq!(
            field_names(&defs[1]),
            vec![
                "type", "view_id", "domain", "context", "res_id", "res_model", "target", "view_mode",
                "mobile_view_mode", "usage", "view_ids", "views", "limit", "group_ids", "search_view_id",
                "embedded_action_ids", "filter", "cache",
            ],
        );
        assert_eq!(
            field_names(&defs[2]),
            vec!["sequence", "view_id", "view_mode", "act_window_id", "multi"],
        );
        assert_eq!(field_names(&defs[3]), vec!["type"]);
        assert_eq!(field_names(&defs[4]), vec!["type", "url", "target"]);
        assert_eq!(
            field_names(&defs[5]),
            vec!["action_id", "code_diff", "current_code", "revision"],
        );
        assert_eq!(field_names(&defs[6]), vec!["action_id", "code"]);
        assert_eq!(field_names(&defs[7]), vec!["action_id", "sequence", "state", "name"]);
        assert_eq!(
            field_names(&defs[8]),
            vec!["type", "tag", "target", "res_model", "context", "params", "params_store"],
        );
        // a few field shapes: the comodels and the selection values
        let actions_fields = defs[0].fields();
        let binding_model = actions_fields.iter().find(|f| f.name == "binding_model_id").unwrap();
        assert_eq!(binding_model.comodel(), Some("ir.model"));
        let todo_fields = defs[7].fields();
        let todo_state = todo_fields.iter().find(|f| f.name == "state").unwrap();
        let todo_selection = match &todo_state.args {
            odoo_orm::fields::FieldArgs::Selection { selection, .. } => selection.clone().unwrap(),
            _ => panic!("state must be a selection"),
        };
        let SelectionSpec::Static(pairs) = todo_selection else { unreachable!() };
        assert_eq!(pairs, vec![("open".to_string(), "To Do".to_string()), ("done".to_string(), "Done".to_string())]);
        // `IrActionsServerHistory._max_entries_per_action` (ir_actions.py:486)
        assert_eq!(server_history::MAX_ENTRIES_PER_ACTION, 100);
        // VIEW_TYPES (ir_actions.py:380)
        assert_eq!(
            VIEW_TYPES,
            &[
                ("list", "List"),
                ("form", "Form"),
                ("graph", "Graph"),
                ("pivot", "Pivot"),
                ("calendar", "Calendar"),
                ("kanban", "Kanban"),
            ],
        );
    }
}
