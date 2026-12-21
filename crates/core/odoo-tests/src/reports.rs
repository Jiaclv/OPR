//! Port of `odoo/tests/reports.py` (unit: tests-case).
//!
//! Helper functions for reports testing.
//!
//! Deviations from the Python, forced by the port's contracts (see the
//! status file): the functions take the `Environment` the caller built
//! instead of the `(cr, uid, context)` triple (`api.Environment(cr, uid,
//! context)` needs the registry in the port); `lxml` is replaced by
//! `odoo_tools::xml_utils` (sxd); the `pdftotext` subprocess is unchanged
//! (an external tool, run like the Python runs it).

use std::time::{SystemTime, UNIX_EPOCH};

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_tools::xml_utils::tree::XmlTree;
use odoo_tools::xml_utils::xpath::xpath_elements;

/// `_logger = logging.getLogger(__name__)` — the target of the log calls.
const TARGET: &str = "odoo.tests.reports";
/// `_test_logger = logging.getLogger('odoo.tests')`
const TEST_TARGET: &str = "odoo.tests";

/// The `log_test` closure of `try_report_action`
/// (`_test_logger.info("  - " + msg)`).
fn log_test(msg: String) {
    log::info!(target: TEST_TARGET, "  - {msg}");
}

/// Try to render a report <rname> with contents of ids
///
/// This function should also check for common pitfalls of reports.
///
/// The Python takes `(cr, uid, rname, ids, data=None, context=None,
/// our_module=None, report_type=None)` and builds the environment from the
/// triple; the port takes the environment (the context is part of it).
/// `our_module` and `report_type` are unused in the Python body, like here.
pub async fn try_report(
    env: &Environment,
    rname: &str,
    ids: &[i64],
    data: Option<&Value>,
    our_module: Option<&str>,
    report_type: Option<&str>,
) -> OdooResult<bool> {
    let _ = (our_module, report_type);
    log::info!(target: TEST_TARGET, "  - Trying {rname}.create({:?})", ids);

    let mut kwargs = Object::new();
    kwargs.insert("data".to_string(), data.cloned().unwrap_or(null));
    let report_model = env.model("ir.actions.report");
    let render = report_model
        .call(
            "_render",
            &[Value::from(rname), Value::from(ids.to_vec())],
            &kwargs,
        )
        .await?;
    let (res_data, res_format) = match render {
        Ret::Value(pair) => {
            let items = pair.as_slice().ok_or_else(|| {
                OdooError::internal("ir.actions.report._render did not return a pair")
            })?;
            let res_data = items.first().cloned().unwrap_or(null);
            let res_format = items.get(1).cloned().unwrap_or(null);
            (res_data, res_format)
        }
        Ret::Records(_) | Ret::None => {
            return Err(OdooError::internal(
                "ir.actions.report._render did not return a pair",
            ));
        }
    };

    if !res_data.is_truthy() {
        return Err(OdooError::internal(format!(
            "Report {rname} produced an empty result!"
        )));
    }

    let res_format = res_format.to_string();
    log::debug!(target: TARGET, "Have a {res_format} report for {rname}, will examine it");
    match res_format.as_str() {
        "pdf" => {
            let res_bytes = res_data.as_binary().unwrap_or(&[]);
            _check_pdf_header(rname, res_bytes)?;
            // `try: tempfile.mkstemp + pdftotext ... except: debug log` — the
            // tool may be missing, the report is still considered correct.
            let res_text = _pdftotext(res_bytes);
            if let Some(res_text) = &res_text {
                for line in _bad_expression_lines(res_text) {
                    log::error!(
                        target: TARGET,
                        "Report {rname} may have bad expression near: \"{}\".",
                        _line_tail(&line),
                    );
                }
            }
            // TODO more checks, what else can be a sign of a faulty report?
        }
        "html" => {}
        _ => {
            log::warn!(
                target: TARGET,
                "Report {rname} produced a \"{res_format}\" chunk, cannot examine it",
            );
            return Ok(false);
        }
    }

    log::info!(target: TEST_TARGET, "  + Report {rname} produced correctly.");
    Ok(true)
}

/// The `%PDF-` header check of `try_report` (factored out for testability):
/// a pdf report must start with the pdf magic bytes.
fn _check_pdf_header(rname: &str, res_data: &[u8]) -> OdooResult<()> {
    if !res_data.starts_with(b"%PDF-") {
        let head = String::from_utf8_lossy(res_data.get(..10).unwrap_or(res_data));
        return Err(OdooError::internal(format!(
            "Report {rname} produced a non-pdf header, {head:?}"
        )));
    }
    Ok(())
}

/// The `tempfile.mkstemp` + `pdftotext` block of `try_report` (factored out
/// for testability): the extracted text, or `None` when anything failed —
/// the Python catches and logs "Unable to parse PDF report: install
/// pdftotext to perform automated tests.". (The port names the temporary
/// file after the process id and the current time; `tempfile` is not a
/// dependency of this crate.)
fn _pdftotext(res_data: &[u8]) -> Option<String> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let mut path = std::env::temp_dir();
    path.push(format!("odoo_test_report_{}_{}.pdf", std::process::id(), nanos));
    std::fs::write(&path, res_data).ok()?;
    let output = std::process::Command::new("pdftotext")
        .args(["-enc", "UTF-8", "-nopgbrk"])
        .arg(&path)
        .arg("-")
        .output();
    let _ = std::fs::remove_file(&path);
    String::from_utf8(output.ok()?.stdout).ok()
}

/// The lines of an extracted report that still contain an unevaluated
/// expression (`[[...]]` or `[ [...]`), factored out of `try_report` (the
/// Python tests `'[[' in line or '[ [' in line` and logs).
fn _bad_expression_lines(res_text: &str) -> Vec<String> {
    res_text
        .lines()
        .filter(|line| line.contains("[[") || line.contains("[ ["))
        .map(str::to_string)
        .collect()
}

/// Python's `line[80:]` — skip the first 80 characters (char-safe slicing).
fn _line_tail(line: &str) -> String {
    line.chars().skip(80).collect()
}

/// Take an ir.actions.act_window and follow it until a report is produced
///
/// :param env: the environment of ``cr``/``uid``/``context`` (the Python
///     builds it from the triple; the port takes it)
/// :param action_id: the integer id of an action, or a reference to xml id
///         of the act_window (can search [our_module.]+xml_id)
/// :param active_model:
/// :param active_ids: call the action as if it had been launched
///         from that model+ids (tree/form view action)
/// :param wiz_data: a dictionary of values to use in the wizard, if needed.
///         They will override (or complete) the default values of the
///         wizard form.
/// :param wiz_buttons: a list of button names, or button icon strings, which
///         should be preferred to press during the wizard.
///         Eg. 'OK' or 'print' icon
/// :param our_module: the name of the calling module (string), like 'account'
#[allow(clippy::too_many_arguments)]
pub async fn try_report_action(
    env: &Environment,
    action_id: &Value,
    active_model: Option<&str>,
    active_ids: Option<&[i64]>,
    wiz_data: Option<&Object>,
    wiz_buttons: &[String],
    our_module: Option<&str>,
) -> OdooResult<bool> {
    let mut our_module = our_module.map(str::to_string);
    if our_module.is_none() {
        if let Some(action_xmlid) = action_id.as_str() {
            if action_xmlid.contains('.') {
                our_module = action_xmlid.split('.').next().map(str::to_string);
            }
        }
    }

    let mut datas: Object = Object::new();
    if let Some(active_model) = active_model {
        datas.insert("model".to_string(), Value::from(active_model));
    }
    if let Some(active_ids) = active_ids {
        datas.insert("ids".to_string(), Value::from(active_ids.to_vec()));
    }

    // `if not wiz_buttons: wiz_buttons = []`
    let wiz_buttons = wiz_buttons.to_vec();

    let (act_model, act_id, act_xmlid) = if let Some(action_xmlid) = action_id.as_str() {
        if action_xmlid.contains('.') {
            // `_, act_xmlid = action_id.split('.', 1)`
            let act_xmlid = action_xmlid.splitn(2, '.').nth(1).unwrap_or(action_xmlid);
            let action = _ref(env, action_xmlid).await?;
            let act_id = _records_id(&action)?;
            (action.model_name().to_string(), act_id, act_xmlid.to_string())
        } else {
            let Some(module) = &our_module else {
                return Err(OdooError::internal(format!(
                    "You cannot only specify action_id \"{action_xmlid}\" without a module name"
                )));
            };
            let action_id_full = format!("{module}.{action_xmlid}");
            let action = _ref(env, &action_id_full).await?;
            let act_id = _records_id(&action)?;
            (action.model_name().to_string(), act_id, action_xmlid.to_string())
        }
    } else {
        // assert isinstance(action_id, int)
        let Some(act_id) = action_id.to_i64() else {
            return Err(OdooError::internal(
                "action_id must be an integer id or an xml id string",
            ));
        };
        // assume that
        let act_model = "ir.actions.act_window".to_string();
        let act_xmlid = format!("<{act_id}>");
        (act_model, act_id, act_xmlid)
    };

    log_test(format!("will be using {act_model} action {act_xmlid} #{act_id}"));
    let action_records = env.model(&act_model).browse(vec![Id::Db(act_id)]);
    let read = action_records.call("read", &[], &Object::new()).await?;
    let action = match read {
        Ret::Value(items) => items
            .as_slice()
            .and_then(|items| items.first())
            .and_then(|item| item.as_object().cloned()),
        _ => None,
    };
    let Some(action) = action else {
        // assert action, "Could not read action %s[%s]"
        return Err(OdooError::validation(format!(
            "Could not read action {act_model}[{act_id}]"
        )));
    };
    let mut action = Value::Object(action);
    let mut datas = datas;
    let mut loop_count = 0;
    while action.is_truthy() {
        loop_count += 1;
        // This part tries to emulate the loop of the Gtk client
        if loop_count > 100 {
            log::info!(target: TARGET, "Passed {loop_count} loops, giving up");
            return Err(OdooError::internal("Too many loops at action"));
        }
        let action_type = action
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        log_test(format!("it is an {action_type} action at loop #{loop_count}"));
        let result = _exec_action(
            &action,
            &mut datas,
            env,
            our_module.as_deref(),
            wiz_data,
            &wiz_buttons,
        )
        .await?;
        let Some(result) = result else {
            break;
        };
        // `if not isinstance(result, dict): break`
        let Some(mut next) = result.as_object().cloned() else {
            break;
        };
        datas = next
            .get("datas")
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        if !datas.is_empty() {
            next.shift_remove("datas");
        }
        action = Value::Object(next);
    }

    Ok(true)
}

/// `env.ref(action_id)` with the error of the Python (`ValueError` when the
/// xml id does not resolve).
async fn _ref(env: &Environment, xml_id: &str) -> OdooResult<Records> {
    env.ref_(xml_id, true)
        .await?
        .ok_or_else(|| OdooError::internal(format!("No action found for xml id {xml_id}")))
}

/// `action.id` of a singleton recordset.
fn _records_id(action: &Records) -> OdooResult<i64> {
    action.ensure_one()?;
    let mut ids = action.int_ids()?;
    match ids.len() {
        1 => Ok(ids.remove(0)),
        _ => Err(OdooError::internal("action.id is not a single integer")),
    }
}

/// `_exec_action(action, datas, env)` of `try_report_action` (taken from
/// client/modules/action/main.py:84 _exec_action()). Returns the result of
/// the pressed button (`None` like the Python early return). The Python
/// closes over `wiz_data` / `wiz_buttons`; the port passes them explicitly.
///
/// A [`Ret::Records`] result of a pressed button becomes `Value::Bool(true)`:
/// the action loop only reads its *dict-ness* (`isinstance(result, dict)`),
/// and a recordset is not a dict — see the status file.
async fn _exec_action(
    action: &Value,
    datas: &mut Object,
    env: &Environment,
    our_module: Option<&str>,
    wiz_data: Option<&Object>,
    wiz_buttons: &[String],
) -> OdooResult<Option<Value>> {
    if matches!(action, Value::Bool(_)) {
        return Ok(None);
    }
    let Some(action_type) = action.get("type").and_then(|v| v.as_str()).map(str::to_string) else {
        // `'type' not in action`
        return Ok(None);
    };

    // Updating the context: Adding the context of action in order to use it on
    // Views called from buttons
    let mut context = env.context().clone();
    if let Some(id) = datas.get("id").filter(|v| v.is_truthy()) {
        context.insert("active_id".to_string(), id.clone());
        context.insert(
            "active_ids".to_string(),
            datas.get("ids").cloned().unwrap_or_else(|| v!([])),
        );
        context.insert(
            "active_model".to_string(),
            datas.get("model").cloned().unwrap_or_else(|| v!(false)),
        );
    }
    let mut action_context = action.get("context").cloned().unwrap_or_else(|| v!({}));
    if let Some(expr) = action_context.as_str().map(str::to_string) {
        let mut eval_context = context.clone();
        action_context = odoo_tools::safe_eval::safe_eval(&expr, Some(&mut eval_context), "eval", None)?;
    }
    if let Some(action_context) = action_context.as_object() {
        for (key, value) in action_context {
            context.insert(key.clone(), value.clone());
        }
    }
    let env = env.derived(None, Some(context), None)?;

    if action_type == "ir.actions.act_window" || action_type == "ir.actions.submenu" {
        Ok(Some(_exec_window_action(action, datas, &env, wiz_data, wiz_buttons).await?))
    } else if action_type == "ir.actions.report" {
        if datas.contains_key("window") {
            datas.shift_remove("window");
        }
        let mut report_datas = datas.clone();
        if report_datas.is_empty() {
            report_datas = action
                .get("datas")
                .and_then(|v| v.as_object().cloned())
                .or_else(|| action.get("data").and_then(|v| v.as_object().cloned()))
                .unwrap_or_default();
        }
        // `datas = datas.copy(); ids = datas.get('ids'); del datas['ids']`
        let ids = report_datas.get("ids").and_then(|v| v.to_ids());
        report_datas.shift_remove("ids");
        let Some(rname) = action.get("report_name").and_then(|v| v.as_str()) else {
            return Err(OdooError::internal("the report action has no report_name"));
        };
        let res = try_report(
            &env,
            rname,
            ids.as_deref().unwrap_or(&[]),
            Some(&Value::Object(report_datas)),
            our_module,
            None,
        )
        .await?;
        Ok(Some(Value::from(res)))
    } else {
        Err(OdooError::internal(format!(
            "Cannot handle action of type {action_type}"
        )))
    }
}

/// The `ir.actions.act_window` / `ir.actions.submenu` branch of
/// `_exec_action`: emulate the view the action opens and press its buttons.
///
/// The result is `Value::Null` when no button produced one (the Python
/// returns `res`, `None` in that case).
async fn _exec_window_action(
    action: &Value,
    datas: &mut Object,
    env: &Environment,
    wiz_data: Option<&Object>,
    wiz_buttons: &[String],
) -> OdooResult<Value> {
    for key in ["res_id", "res_model", "view_mode", "limit", "search_view_id"] {
        let value = action
            .get(key)
            .cloned()
            .or_else(|| datas.get(key).cloned())
            .unwrap_or(null);
        datas.insert(key.to_string(), value);
    }

    let mut view_id: Option<i64> = None;
    let mut view_type: Option<String> = None;
    let views = action.get("views");
    if views.is_some_and(Value::is_truthy) {
        let views = views.expect("checked");
        if let Some(list) = views.as_slice() {
            if let Some(first) = list.first() {
                // `view_id, view_type = action['views'][0]`
                if let Some(pair) = first.as_slice() {
                    view_id = pair.first().and_then(Value::to_i64);
                    if let Some(second) = pair.get(1) {
                        view_type = second.as_str().map(str::to_string);
                        datas.insert("view_mode".to_string(), second.clone());
                    }
                }
            }
        } else if let Some(view_id_value) = action.get("view_id").filter(|v| v.is_truthy()) {
            view_id = view_id_value.idx(0).and_then(Value::to_i64);
        }
    } else if let Some(view_id_value) = action.get("view_id").filter(|v| v.is_truthy()) {
        view_id = view_id_value.idx(0).and_then(Value::to_i64);
    }

    if view_type.is_none() {
        if let Some(view_id) = view_id {
            let view = env.model("ir.ui.view").browse(vec![Id::Db(view_id)]);
            view_type = view.get("type").await?.as_str().map(str::to_string);
        } else {
            let view_mode = action
                .get("view_mode")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(|| OdooError::internal("the action has no view_mode"))?;
            view_type = view_mode.split(',').next().map(str::to_string);
        }
    }
    let view_type = view_type.unwrap_or_default();

    // assert datas['res_model'], "Cannot use the view without a model"
    let Some(res_model) = datas
        .get("res_model")
        .filter(|v| v.is_truthy())
        .and_then(|v| v.as_str().map(str::to_string))
    else {
        return Err(OdooError::validation("Cannot use the view without a model"));
    };
    // Here, we have a view that we need to emulate
    log_test(format!(
        "will emulate a {view_type} view: {res_model}#{}",
        view_id.map(|id| id.to_string()).unwrap_or_else(|| "?".to_string()),
    ));

    let model = env.model(&res_model);
    let view_id_value = view_id.map(Value::from).unwrap_or_else(|| Value::from(false));
    let view_res = model
        .call(
            "get_view",
            &[view_id_value, Value::from(view_type.as_str())],
            &Object::new(),
        )
        .await?;
    let Ret::Value(view_res) = view_res else {
        return Err(OdooError::internal("get_view did not return a dict"));
    };
    let Some(arch) = view_res
        .get("arch")
        .filter(|v| v.is_truthy())
        .and_then(|v| v.as_str().map(str::to_string))
    else {
        // assert view_res and view_res.get('arch'), "Did not return any arch for the view"
        return Err(OdooError::validation("Did not return any arch for the view"));
    };

    let mut view_data: Object = Object::new();
    let fields = _arch_field_names(&arch)?;
    if !fields.is_empty() {
        let defaults = model
            .call(
                "default_get",
                &[Value::from(fields.iter().map(String::as_str).collect::<Vec<_>>())],
                &Object::new(),
            )
            .await?;
        if let Ret::Value(Value::Object(defaults)) = defaults {
            view_data = defaults;
        }
    }
    if let Some(Value::Object(form)) = datas.get("form") {
        for (key, value) in form {
            view_data.insert(key.clone(), value.clone());
        }
    }
    if let Some(wiz_data) = wiz_data {
        for (key, value) in wiz_data {
            view_data.insert(key.clone(), value.clone());
        }
    }
    log::debug!(target: TARGET, "View data is: {view_data:?}");

    let model_class = env.registry().get_model(&res_model)?;
    for fk in &fields {
        // Default fields returns list of int, while at create()
        // we need to send a [(6,0,[int,..])]
        let Some(field) = model_class.fields.get(fk) else {
            return Err(OdooError::internal(format!(
                "the model {res_model} has no field {fk}"
            )));
        };
        let field_type = field.ty.python_name();
        if let Some(wrapped) = _wrap_one2many_value(field_type, view_data.get(fk)) {
            view_data.insert(fk.clone(), wrapped);
        }
    }

    let (action_name, mut buttons) = _arch_buttons(&arch, action.get("name"), wiz_buttons)?;
    let action_name = action_name.unwrap_or_default();

    if !datas.get("res_id").is_some_and(Value::is_truthy) {
        // it is probably an orm_memory object, we need to create
        // an instance
        let created = model
            .call("create", &[Value::Object(view_data)], &Object::new())
            .await?;
        let Ret::Records(created) = created else {
            return Err(OdooError::internal("create did not return a recordset"));
        };
        let new_id = _records_id(&created)?;
        datas.insert("res_id".to_string(), Value::from(new_id));
    }

    if buttons.is_empty() {
        return Err(OdooError::validation(
            "view form doesn't have any buttons to press!",
        ));
    }

    buttons.sort_by_key(|button| button.weight);
    log::debug!(
        target: TARGET,
        "Buttons are: {}",
        buttons
            .iter()
            .map(|button| format!("{}: {}", button.string, button.weight))
            .collect::<Vec<_>>()
            .join(", "),
    );

    let Some(res_id) = datas.get("res_id").and_then(Value::to_i64) else {
        return Err(OdooError::internal("the action has no res_id to browse"));
    };
    let mut res: Option<Value> = None;
    while !buttons.is_empty() && res.is_none() {
        let button = buttons.pop().expect("checked above");
        log_test(format!(
            "in the \"{}\" form, I will press the \"{}\" button.",
            action_name, button.string,
        ));
        if button.type_.is_empty() {
            log_test(format!("the \"{}\" button has no type, cannot use it", button.string));
            continue;
        }
        if button.type_ == "object" {
            // there we are! press the button!
            let rec = env.model(&res_model).browse(vec![Id::Db(res_id)]);
            let has_method = env
                .registry()
                .get_model(&res_model)
                .map(|class| class.methods.contains_key(&button.name))
                .unwrap_or(false);
            if !has_method {
                log::error!(
                    target: TARGET,
                    "The {res_model} model doesn't have a {} attribute!",
                    button.name,
                );
                continue;
            }
            res = match rec.call(&button.name, &[], &Object::new()).await? {
                Ret::Value(value) => Some(value),
                Ret::Records(_) => {
                    // not a dict: the action loop stops on it
                    Some(v!(true))
                }
                Ret::None => None,
            };
            break;
        } else {
            log::warn!(
                target: TARGET,
                "in the \"{}\" form, the \"{}\" button has unknown type {}",
                action_name,
                button.string,
                button.type_,
            );
        }
    }
    Ok(res.unwrap_or(null))
}

/// One `<button>` of the arch, with its weight (the dicts of the Python).
#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    /// `button.getAttribute('name')`
    pub name: String,
    /// `button.getAttribute('string') or '?%s' % len(buttons)`
    pub string: String,
    /// `button.getAttribute('type')`
    pub type_: String,
    /// the preference weight: `default_focus` +20, matching `string` +30,
    /// matching `icon` +10.
    pub weight: i32,
}

/// The button extraction of `_exec_action` (factored out for testability).
/// Returns the action name — the action's `name`, or the root element's
/// `name` attribute — and the buttons, with the cancel buttons skipped
/// (`special="cancel"` or `icon="cancel"`).
///
/// The Python wraps this in `try/except` and raises `AssertionError` on a
/// parse failure after warning "Cannot resolve the view arch and locate the
/// buttons!".
fn _arch_buttons(
    arch: &str,
    action_name: Option<&Value>,
    wiz_buttons: &[String],
) -> OdooResult<(Option<String>, Vec<Button>)> {
    let Ok(tree) = XmlTree::parse_str(arch) else {
        // `_logger.warning(..., exc_info=True); raise AssertionError(e.args[0])`
        return Err(OdooError::validation(
            "Cannot resolve the view arch and locate the buttons!",
        ));
    };
    let Some(root) = tree.root_element() else {
        return Err(OdooError::validation(
            "Cannot resolve the view arch and locate the buttons!",
        ));
    };
    // `action_name = dom_doc.documentElement.getAttribute('name')`
    let arch_action_name = root.get("name").map(str::to_string);
    let action_name = match action_name {
        Some(name) if name.is_truthy() && !name.is_null() => {
            name.as_str().map(str::to_string).or(arch_action_name)
        }
        _ => arch_action_name,
    };

    let mut buttons = Vec::new();
    for element in xpath_elements(root, "//button", &[])
        .map_err(|e| OdooError::internal(format!("Cannot evaluate the arch buttons: {e}")))?
    {
        let attribute = |name: &str| element.get(name).unwrap_or_default().to_string();
        let mut button_weight = 0;
        if attribute("special") == "cancel" {
            continue;
        }
        if attribute("icon") == "cancel" {
            continue;
        }
        if attribute("default_focus") == "1" {
            button_weight += 20;
        }
        let string_attribute = attribute("string");
        let icon_attribute = attribute("icon");
        if wiz_buttons.contains(&string_attribute) {
            button_weight += 30;
        } else if wiz_buttons.contains(&icon_attribute) {
            button_weight += 10;
        }
        let string = if string_attribute.is_empty() {
            format!("?{}", buttons.len())
        } else {
            string_attribute
        };
        buttons.push(Button {
            name: attribute("name"),
            string,
            type_: attribute("type"),
            weight: button_weight,
        });
    }
    Ok((action_name, buttons))
}

/// The `//field[not(ancestor::field)]` names of `_exec_action` (factored out
/// for testability): the fields of the arch that are not inside another
/// field.
fn _arch_field_names(arch: &str) -> OdooResult<Vec<String>> {
    let tree = XmlTree::parse_str(arch)
        .map_err(|_| OdooError::validation("Cannot resolve the view arch and locate the buttons!"))?;
    let Some(root) = tree.root_element() else {
        return Ok(Vec::new());
    };
    Ok(xpath_elements(root, "//field[not(ancestor::field)]", &[])
        .map_err(|e| OdooError::internal(format!("Cannot evaluate the arch fields: {e}")))?
        .into_iter()
        .map(|element| element.get("name").unwrap_or_default().to_string())
        .collect())
}

/// The `(6, 0, ids)` wrap of `_exec_action` (factored out for testability):
/// default_get returns plain lists of ids for one2many/many2many fields,
/// while at create() we need to send a `[(6, 0, [ids...])]` command.
/// Returns `None` when the value must stay as it is.
fn _wrap_one2many_value(field_type: &str, value: Option<&Value>) -> Option<Value> {
    if field_type != "one2many" && field_type != "many2many" {
        return None;
    }
    // `view_data.get(fk, False)` — falsy values are left alone
    let value = value?;
    if !value.is_truthy() {
        return None;
    }
    let items = value.as_slice()?;
    // `not isinstance(view_data[fk][0], tuple)` — already a command
    if items.first().is_some_and(|item| matches!(item, Value::Tuple(_))) {
        return None;
    }
    Some(Value::from(vec![Value::Tuple(vec![
        Value::Int(6),
        Value::Int(0),
        value.clone(),
    ])]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_check_pdf_header() {
        _check_pdf_header("r", b"%PDF-1.7 ...").unwrap();
        assert!(_check_pdf_header("r", b"not a pdf").is_err());
        assert!(_check_pdf_header("r", b"%PDF").is_err(), "truncated magic");
        assert!(_check_pdf_header("r", b"").is_err());
    }

    #[test]
    fn test_bad_expression_lines() {
        let text = "Total: 100\nSub: [[dict(o)]], rest\nfoo [ [x] ] bar\nclean\n";
        let lines = _bad_expression_lines(text);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("[[dict(o)]]"));
        assert!(lines[1].contains("[ [x] ]"));
        // Python's `line[80:]`: the first 80 characters are skipped
        let long = format!("{}[[late]]", "x".repeat(80));
        assert_eq!(_line_tail(&long), "[[late]]");
    }

    #[test]
    fn test_arch_field_names_skips_nested_fields() {
        let arch = "<form><field name='a'/><group><field name='inner'><field name='nested'/></field></group></form>";
        let fields = _arch_field_names(arch).unwrap();
        assert_eq!(fields, ["a", "inner"]);
    }

    #[test]
    fn test_wrap_one2many_value() {
        let ids = v!([1, 2]);
        // a plain list of ids is wrapped into a [(6, 0, ids)] command
        let wrapped = _wrap_one2many_value("one2many", Some(&ids)).unwrap();
        let wrapped = wrapped.as_slice().unwrap();
        assert_eq!(wrapped.len(), 1);
        let command = wrapped[0].as_slice().unwrap();
        assert_eq!(command[0], v!(6));
        assert_eq!(command[1], v!(0));
        assert_eq!(command[2], v!([1, 2]));

        // a value that is already a command list is left alone
        let command = Value::from(vec![Value::Tuple(vec![Value::Int(6), Value::Int(0), v!([1])])]);
        assert!(_wrap_one2many_value("one2many", Some(&command)).is_none());
        // other field types, falsy and missing values are left alone
        assert!(_wrap_one2many_value("many2one", Some(&ids)).is_none());
        assert!(_wrap_one2many_value("one2many", Some(&v!([]))).is_none());
        assert!(_wrap_one2many_value("one2many", None).is_none());
    }

    #[test]
    fn test_arch_buttons_weights() {
        let arch = "<form name='MyWizard'>\
                    <button name='cancel' string='Cancel' special='cancel'/>\
                    <button name='cancel2' string='Nope' icon='cancel'/>\
                    <button name='do_it' string='OK' type='object' default_focus='1'/>\
                    <button name='print_it' string='print' type='object'/>\
                    <button name='by_icon' icon='printer' type='object'/>\
                    <button name='anon' type='object'/>\
                    </form>";
        let (action_name, buttons) = _arch_buttons(
            arch,
            None,
            &["print".to_string(), "printer".to_string()],
        )
        .unwrap();
        // the arch root provides the action name
        assert_eq!(action_name.as_deref(), Some("MyWizard"));
        assert_eq!(buttons.len(), 4);
        assert_eq!(buttons[0].string, "OK");
        assert_eq!(buttons[0].weight, 20);
        assert_eq!(buttons[1].string, "print");
        assert_eq!(buttons[1].weight, 30);
        // the icon-matched button has no string attribute: `'?%s' % len(buttons)`
        assert_eq!(buttons[2].string, "?2");
        assert_eq!(buttons[2].weight, 10);
        assert_eq!(buttons[2].name, "by_icon");
        assert_eq!(buttons[3].string, "?3");
        assert_eq!(buttons[3].weight, 0);
        assert_eq!(buttons[3].name, "anon");

        // an action name wins over the arch root's
        let (action_name, _) = _arch_buttons(arch, Some(&v!("FromAction")), &[]).unwrap();
        assert_eq!(action_name.as_deref(), Some("FromAction"));
    }

    #[test]
    fn test_arch_buttons_parse_failure_is_an_assertion() {
        // the Python catches the parse error and raises AssertionError
        let error = _arch_buttons("<not xml", None, &[]).unwrap_err();
        assert!(matches!(error, OdooError::ValidationError(_)));
    }
}
