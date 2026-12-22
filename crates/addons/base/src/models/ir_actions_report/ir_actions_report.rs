//! Port of `odoo/addons/base/models/ir_actions_report.py` (unit base-ir-actions-report).
//!
//! `IrActionsReport` (`ir.actions.report`): the report actions, the report
//! lookup (`_get_report` / `_get_report_from_name`), the rendering context,
//! and the QWeb/PDF rendering entry points. The rendering engine calls
//! (`ir.qweb`, the PDF engines) are `todo!()` at the exact Python lines until
//! the ir.qweb engine exists; the base `_run_pdf_engine` implementations keep
//! the Python `NotImplementedError`s.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::{operators, Domain};
use odoo_orm::fields::{FieldArgs, FieldDef, IndexSpec, SelectionSpec, TranslateSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::barcode::{check_barcode_encoding, createBarcodeDrawing, get_barcode_font};
use odoo_tools::json::scriptsafe;
use odoo_tools::pdf::{PdfFileWriter, PdfReader};
use odoo_tools::safe_eval::{const_eval, safe_eval, time_module};
use odoo_tools::xml_utils::serialize::tostring;
use odoo_tools::xml_utils::tree::{XmlNode, XmlTree};
use odoo_tools::xml_utils::xpath::xpath_elements;

/// Python `_logger = logging.getLogger(__name__)`.
const LOGGER: &str = "odoo.addons.base.models.ir_actions_report";

/// `ir.actions.report` (a `models.Model`): defines the model and extends
/// `ir.actions.actions` (`_name = _inherit`-shaped declaration).
pub struct IrActionsReport;

impl ModelDef for IrActionsReport {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.actions.actions".into()],
            ..ModelMeta::new("ir.actions.report")
                .description("Report Action")
                .table("ir_act_report_xml")
                .order("name, id")
                .allow_sudo_commands(false)
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("type").default(v!("ir.actions.report")),
            // `binding_type = fields.Selection(default='report')`: only the
            // default is redefined here; the selection list stays the one of
            // `ir.actions.actions` (a redefinition updates the previous field
            // parameter by parameter).
            {
                let mut field = FieldDef::selection("binding_type", SelectionSpec::Static(Vec::new()));
                if let FieldArgs::Selection { selection, .. } = &mut field.args {
                    *selection = None;
                }
                field.default(v!("report"))
            },
            FieldDef::char("model").string("Model Name").required(true),
            FieldDef::many2one("model_id", "ir.model")
                .string("Model")
                .compute("_compute_model_id")
                .search("_search_model_id"),
            FieldDef::selection(
                "report_type",
                SelectionSpec::Static(vec![
                    ("qweb-html".into(), "HTML".into()),
                    ("qweb-pdf".into(), "PDF".into()),
                    ("qweb-text".into(), "Text".into()),
                ]),
            )
            .required(true)
            .default(v!("qweb-pdf"))
            .string("Format")
            .help(
                "The type of the report that will be rendered, each one having its own rendering method. \
                 HTML means the report will be opened directly in your browser, PDF means the report will \
                 be generated and downloaded by the user.",
            ),
            FieldDef::char("report_name").string("Technical Name").required(true),
            FieldDef::many2many("group_ids", "res.groups", "res_groups_report_rel", "uid", "gid")
                .string("Groups"),
            FieldDef::boolean("multi")
                .string("On Multiple Doc.")
                .help("If set to true, the action will not be displayed on the right toolbar of a form view."),
            FieldDef::many2one("paperformat_id", "report.paperformat")
                .string("Paper Size")
                .index(IndexSpec::BTreeNotNull),
            FieldDef::char("print_report_name")
                .string("Printed Report Name")
                .translate(TranslateSpec::Bool(true))
                .help(
                    "This is the filename of the report going to download. Keep empty to not change the \
                     report filename. You can use a python expression with the 'object' and 'time' variables.",
                ),
            FieldDef::boolean("save_as_attachment")
                .help("Whether the report is saved as attachment when it is printed"),
            FieldDef::boolean("attachment_use")
                .string("Reload from attachment")
                .help(
                    "If enabled, then the second time the user prints with same attachment name, it returns \
                     the previous report.",
                ),
            FieldDef::char("attachment")
                .string("Attachment Name")
                .help(
                    "This is the filename of the attachment used to store the printing result. Keep empty to \
                     not save the printed reports. You can use a python expression with the object and time \
                     variables.",
                ),
            FieldDef::char("domain")
                .string("Domain")
                .help("If set, the action will only appear on records that matches the domain."),
            // `fields.Many2many('ir.ui.view', compute=...)`: a computed
            // many2many without a relation table.
            FieldDef::many2many("linked_view_ids", "ir.ui.view", "", "", "")
                .compute("_compute_linked_view_ids"),
            FieldDef::integer("linked_view_count").compute("_compute_linked_view_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_linked_view_ids", _compute_linked_view_ids).depends(&["report_name"]),
            Method::new("_compute_model_id", _compute_model_id).depends(&["model"]),
            Method::new("_onchange_model_id", _onchange_model_id).onchange(&["model_id"]),
            Method::new("_onchange_name", _onchange_name).onchange(&["name"]),
            Method::new("_search_model_id", _search_model_id),
            Method::new("_get_readable_fields", _get_readable_fields),
            Method::new("associated_view", associated_view),
            Method::new("create_action", create_action),
            Method::new("unlink_action", unlink_action),
            Method::new("retrieve_attachment", retrieve_attachment),
            Method::new("get_pdf_engine_state", get_pdf_engine_state).model(),
            Method::new("get_paperformat", get_paperformat),
            Method::new("get_paperformat_by_xmlid", get_paperformat_by_xmlid),
            Method::new("_get_layout", _get_layout),
            Method::new("_get_report_url", _get_report_url),
            Method::new("_prepare_html", _prepare_html),
            Method::new("_get_report_from_name", _get_report_from_name).model(),
            Method::new("_get_report", _get_report).model(),
            Method::new("barcode", barcode).model(),
            Method::new("get_available_barcode_masks", get_available_barcode_masks).model(),
            Method::new("_render_template", _render_template),
            Method::new("_handle_merge_pdfs_error", _handle_merge_pdfs_error),
            Method::new("_merge_pdfs", _merge_pdfs).model(),
            Method::new("_render_qweb_pdf_prepare_streams", _render_qweb_pdf_prepare_streams),
            Method::new(
                "_prepare_pdf_report_attachment_vals_list",
                _prepare_pdf_report_attachment_vals_list,
            ),
            Method::new("_pre_render_qweb_pdf", _pre_render_qweb_pdf),
            Method::new("_render_qweb_pdf", _render_qweb_pdf),
            Method::new("_render_qweb_text", _render_qweb_text).model(),
            Method::new("_render_qweb_html", _render_qweb_html).model(),
            Method::new("_get_rendering_context_model", _get_rendering_context_model),
            Method::new("_get_rendering_context", _get_rendering_context),
            Method::new("_get_pdf_engine", _get_pdf_engine),
            Method::new("_run_image_engine", _run_image_engine),
            Method::new("_run_pdf_engine", _run_pdf_engine).model(),
            Method::new("_run_pdf_engine_without_processing", _run_pdf_engine_without_processing).model(),
            Method::new("_render", _render).model(),
            Method::new("report_action", report_action),
            Method::new(
                "_action_configure_external_report_layout",
                _action_configure_external_report_layout,
            ),
            Method::new("get_valid_action_reports", get_valid_action_reports),
            Method::new("_prepare_local_attachments", _prepare_local_attachments).model(),
        ]
    }
}

//
// Free helpers (not registered as model methods)
//

/// The legacy list form of a domain, as `search` accepts it.
fn domain_value(domain: &Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// Whether a legacy `Value` is the list form of a domain (Python
/// `isinstance(value, Domain)` in `_search_model_id`): a non-empty array of
/// `[field, operator, value]` triples.
fn is_domain_value(value: &Value) -> bool {
    match value {
        Value::Array(items) => {
            !items.is_empty()
                && items
                    .iter()
                    .all(|item| matches!(item, Value::Array(leaf) if leaf.len() == 3))
        }
        _ => false,
    }
}

/// The result of a method call as a `Value`.
fn ret_value(ret: Ret) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal("the method did not return a value")),
    }
}

/// The result of a method call as an `Object` (a dict in Python).
fn ret_object(ret: Ret) -> OdooResult<Object> {
    match ret {
        Ret::Value(Value::Object(object)) => Ok(object),
        Ret::None => Ok(Object::new()),
        _ => Err(OdooError::internal("the method did not return a dict")),
    }
}

/// The result of a method call as a recordset.
fn ret_records(ret: Ret) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal("the method did not return a recordset")),
    }
}

/// `safe_eval(self.attachment, {'object': record, 'time': time})`
/// (ir_actions_report.py:160, 648): evaluate a report expression with the
/// record as `object`.
///
/// Python binds the live recordset; `Value` cannot carry one, so the port
/// binds a snapshot of the record's field values (plain attribute access like
/// `object.name` keeps working; calling methods on `object` is not available).
/// Listed under Deviations in the status file.
async fn eval_object_expr(expr: &str, record: &Records) -> OdooResult<Value> {
    let fnames: Vec<&str> = record.class().fields.keys().map(String::as_str).collect();
    let values = record.read(Some(&fnames), "_classic_read").await?;
    let snapshot = values
        .into_iter()
        .next()
        .ok_or_else(|| OdooError::missing(format!("record {record} does not exist")))?;
    let mut context = vals! {"object": Value::Object(snapshot), "time": time_module()};
    safe_eval(expr, Some(&mut context), "eval", None)
}

/// The defaults table of `barcode`: resolve `kwargs` against the defaults with
/// the Python validators, convert the barcode types (UPCA -> EAN13, auto,
/// invalid EAN -> Code128) and build the drawing options. The "Barcode too
/// large" check happens here, like in the Python method.
fn barcode_options(barcode_type: &str, value: &str, kwargs: &Object) -> OdooResult<(String, Object)> {
    let arg = |key: &str| -> Option<Value> { kwargs.get(key).cloned() };
    // `int(x)` -- the values may arrive as strings from the controller query
    let int_validator = |value: Value| -> OdooResult<i64> {
        match value {
            Value::Int(i) => Ok(i),
            Value::Str(s) => s.trim().parse::<i64>().map_err(|_| {
                OdooError::internal(format!("invalid literal for int() with base 10: '{s}'"))
            }),
            other => other.to_i64().ok_or_else(|| {
                OdooError::internal(format!(
                    "int() argument must be a string or a number, got {}",
                    other.type_name()
                ))
            }),
        }
    };
    // `lambda x: bool(int(x))`
    let bool_int_validator = |value: Value| -> OdooResult<bool> { Ok(int_validator(value)? != 0) };

    let width = int_validator(arg("width").unwrap_or(v!(600)))?;
    let height = int_validator(arg("height").unwrap_or(v!(100)))?;
    let humanreadable = bool_int_validator(arg("humanreadable").unwrap_or(v!(false)))?;
    let quiet = bool_int_validator(arg("quiet").unwrap_or(v!(true)))?;
    let mask = arg("mask").unwrap_or(null);
    let mut bar_border = int_validator(arg("barBorder").unwrap_or(v!(4)))?;
    // The QR code can have different layouts depending on the Error Correction Level
    // See: https://en.wikipedia.org/wiki/QR_code#Error_correction
    // Level 'L' - up to 7% damage   (default)
    // Level 'M' - up to 15% damage  (i.e. required by l10n_ch QR bill)
    // Level 'Q' - up to 25% damage
    // Level 'H' - up to 30% damage
    let bar_level = match arg("barLevel").unwrap_or(v!("L")).as_str() {
        Some(level @ ("L" | "M" | "Q" | "H")) => level.to_string(),
        _ => "L".to_string(),
    };

    if width * height > 1200000 || width.max(height) > 10000 {
        return Err(OdooError::internal("Barcode too large"));
    }

    let mut barcode_type = barcode_type.to_string();
    let mut value = value.to_string();
    if barcode_type == "UPCA" && matches!(value.len(), 11 | 12 | 13) {
        barcode_type = "EAN13".to_string();
        if matches!(value.len(), 11 | 12) {
            value = format!("0{value}");
        }
    } else if barcode_type == "auto" {
        // `symbology_guess = {8: 'EAN8', 13: 'EAN13'}`
        barcode_type = match value.len() {
            8 => "EAN8",
            13 => "EAN13",
            _ => "Code128",
        }
        .to_string();
    } else if barcode_type == "QR" {
        // for `QR` type, `quiet` is not supported. And is simply ignored.
        // But we can use `barBorder` to get a similar behaviour.
        // quiet=True & barBorder=4 by default, remove border only if quiet=False
        if !quiet {
            bar_border = 0;
        }
    }

    if (barcode_type == "EAN8" || barcode_type == "EAN13")
        && !check_barcode_encoding(&value, &barcode_type)?
    {
        // If the barcode does not respect the encoding specifications, convert
        // its type into Code128. Otherwise, the report-lab method may return a
        // barcode different from its value.
        barcode_type = "Code128".to_string();
    }

    let mut options = vals! {
        "width": width,
        "height": height,
        "quiet": quiet,
        "mask": mask,
        "barBorder": bar_border,
        "barLevel": bar_level,
    };
    options.insert("humanReadable".into(), Value::from(humanreadable));
    if humanreadable {
        options.insert("fontName".into(), Value::from(get_barcode_font()));
    }
    Ok((barcode_type, options))
}

/// The streams collected by `_render_qweb_pdf_prepare_streams`, one entry per
/// record (or the `False` key of the Python dict): the report content and the
/// id of the attachment it was (re)loaded from. The Python dict keys are
/// record ids and `False`; the port keeps `(key, entry)` pairs in order.
#[derive(Debug, Clone)]
struct CollectedStream {
    /// The report content (`None` until produced).
    stream: Option<Vec<u8>>,
    /// The id of the existing attachment (`None` when there is none; the
    /// Python dict carries the attachment recordset, `Value` cannot).
    attachment: Option<i64>,
}

impl CollectedStream {
    /// The dict shape the method results cross the dynamic calls as.
    fn to_value(&self) -> Value {
        v!({
            "stream": match &self.stream {
                Some(bytes) => Value::binary(bytes.clone()),
                None => null,
            },
            "attachment": match self.attachment {
                Some(id) => v!(id),
                None => null,
            },
        })
    }

    /// Parse the value back (the inverse of `to_value`).
    fn from_value(value: &Value) -> OdooResult<CollectedStream> {
        let stream = value.get("stream").unwrap_or(&null);
        let attachment = value.get("attachment").unwrap_or(&null);
        Ok(CollectedStream {
            stream: match stream {
                Value::Binary(bytes) => Some(bytes.clone()),
                _ => None,
            },
            attachment: attachment.to_i64(),
        })
    }
}

/// The `collected_streams` dict of `_render_qweb_pdf_prepare_streams` as a
/// `Value::Array` of `(res_id_or_false, entry)` pairs.
fn collected_streams_value(streams: &[(Value, CollectedStream)]) -> Value {
    Value::from_vec(
        streams
            .iter()
            .map(|(key, entry)| Value::Tuple(vec![key.clone(), entry.to_value()]))
            .collect::<Vec<_>>(),
    )
}

/// The inverse of [`collected_streams_value`].
fn collected_streams_from_value(value: &Value) -> OdooResult<Vec<(Value, CollectedStream)>> {
    let items = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("collected_streams is not a list of pairs"))?;
    let mut streams = Vec::with_capacity(items.len());
    for item in items {
        let pair = item
            .as_slice()
            .ok_or_else(|| OdooError::internal("collected_streams entry is not a pair"))?;
        if pair.len() != 2 {
            return Err(OdooError::internal("collected_streams entry is not a pair of two items"));
        }
        streams.push((pair[0].clone(), CollectedStream::from_value(&pair[1])?));
    }
    Ok(streams)
}

/// `_merge_pdfs(streams, handle_error=None)`: merge the PDF streams with
/// pypdf, reporting the failing stream indexes to `handle_error` (or raising
/// the `UserError` of `_handle_merge_pdfs_error` when there is none). The
/// Python `streams.append(result_stream)` mutation of the caller's list is
/// dropped -- the merged bytes are the return value.
fn merge_pdfs_streams(streams: &[&[u8]], handle_error: Option<&mut dyn FnMut(usize)>) -> OdooResult<Vec<u8>> {
    let mut writer = PdfFileWriter::new()?;
    let mut handle_error = handle_error;
    for (index, stream) in streams.iter().enumerate() {
        let outcome = match PdfReader::new(stream) {
            Ok(reader) => writer.append_pages_from_reader(&reader),
            Err(error) => Err(error),
        };
        if let Err(_error) = outcome {
            // Python catches (PdfReadError, TypeError, NotImplementedError, ValueError)
            match handle_error.take() {
                Some(handle) => handle(index),
                None => return Err(OdooError::user("Odoo is unable to merge the generated PDFs.")),
            }
        }
    }
    writer
        .write_stream()
        .map_err(|_error: OdooError| OdooError::user("Odoo is unable to merge the generated PDFs."))
}

/// `self._get_layout()` -- the web.minimal_layout view, or an empty recordset.
async fn get_layout_of(recs: &Records) -> OdooResult<Records> {
    ret_records(recs.call("_get_layout", &[], &Object::new()).await?)
}

/// `self._get_report_url(layout=layout)` -- the `report.url` parameter, or the
/// base url of the layout (or of the report itself). The Python default
/// parameter `layout=None` is `Option<&Records>` here; the registered method
/// only ever receives `None` (a recordset cannot cross the calling
/// convention).
async fn report_url_of(recs: &Records, layout: Option<&Records>) -> OdooResult<String> {
    let ret = recs
        .model("ir.config_parameter")
        .sudo(true)
        .call("get_str", &[v!("report.url")], &Object::new())
        .await?;
    let report_url = ret_value(ret)?;
    if report_url.is_truthy() {
        return Ok(report_url.to_string());
    }
    // `(layout or self._get_layout() or self).get_base_url()`
    let target = match layout {
        Some(layout) if !layout.is_empty() => layout.clone(),
        _ => {
            let fallback = get_layout_of(recs).await?;
            if fallback.is_empty() {
                recs.clone()
            } else {
                fallback
            }
        }
    };
    target.get_base_url().await
}

/// `self._get_pdf_engine(report, default_engine)` -- resolve the PDF engine
/// name from the report settings and the db fallback. The Python `report`
/// parameter (a recordset) is `Option<&Records>`; the registered method only
/// ever receives `None`.
async fn get_pdf_engine_of(recs: &Records, report: Option<&Records>, default_engine: &str) -> OdooResult<String> {
    // `(getattr(report, 'report_type', '') or '').lower()`
    let report_type = match report {
        Some(report) if !report.is_empty() => report.get("report_type").await?.to_string().to_lowercase(),
        _ => String::new(),
    };
    let engine_name = if let Some(stripped) = report_type.strip_prefix("qweb-pdf-") {
        stripped.to_string()
    } else {
        // Low-level PDF rendering methods require an explicit PDF engine.
        let ret = recs
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[v!("report.pdf_engine_default")], &Object::new())
            .await?;
        let engine = ret_value(ret)?.to_string();
        if engine.is_empty() {
            "html".to_string()
        } else {
            engine
        }
    };
    Ok(if !engine_name.is_empty() && engine_name != "html" {
        engine_name
    } else {
        default_engine.to_string()
    })
}

/// `_get_rendering_context_model(report)` -- the name of the custom rendering
/// model of a report (`report.<report_name>`), or `None`. Python returns the
/// model class; the port returns its name (a class is not a `Value`).
async fn rendering_context_model_name(recs: &Records, report: &Records) -> OdooResult<Option<String>> {
    let report_name = report.get("report_name").await?.to_string();
    let report_model_name = format!("report.{report_name}");
    if recs.env().contains_model(&report_model_name) {
        Ok(Some(report_model_name))
    } else {
        Ok(None)
    }
}

/// The value of the `_render`/`_render_qweb_*` `docids` parameter as a list of
/// ids (`Value` array of ints).
fn ids_of(value: &Value) -> Vec<i64> {
    value.to_ids().unwrap_or_default()
}

/// `modules.module.current_test` -- the flag the test harness sets while it
/// runs (`odoo/modules/module.py`, unit modules-loading). The config part of
/// the Python disjunction (`tools.config['test_enable']`) is checked at the
/// call site.
fn current_test_flag() -> bool {
    todo!("TODO(port): ir_actions_report.py:671 uses modules.module.current_test (unit modules-loading)")
}

odoo_orm::method! {
    /// `@api.depends('report_name') def _compute_linked_view_ids(self)`
    async fn _compute_linked_view_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python keys the suffixes by record; the port keeps (index, suffix).
        let mut suffixes: Vec<(usize, String)> = Vec::new();
        for (index, action) in recs.iter().enumerate() {
            let report_name = action.get("report_name").await?;
            let name = report_name.as_str().unwrap_or_default();
            if let Some((_prefix, suffix)) = name.split_once('.') {
                suffixes.push((index, suffix.to_string()));
            }
        }
        // Domain('type', '=', 'qweb') & Domain.OR(Domain('name', 'ilike', suffix) ...)
        let views = if suffixes.is_empty() {
            recs.model("ir.ui.view").browse(())
        } else {
            let domain = Domain::condition("type", "=", v!("qweb")).and_(Domain::or_all(
                suffixes
                    .iter()
                    .map(|(_, suffix)| Domain::condition("name", "ilike", Value::from(suffix.as_str()))),
            ));
            recs.model("ir.ui.view").search(&domain_value(&domain), 0, None, None).await?
        };
        for (index, action) in recs.iter().enumerate() {
            let suffix = suffixes.iter().find(|(i, _)| *i == index).map(|(_, s)| s.as_str());
            let linked = match suffix {
                Some(suffix) => views
                    .filtered_domain(&Domain::condition("name", "ilike", Value::from(suffix)))
                    .await?,
                None => views.browse(()),
            };
            action
                .set(
                    "linked_view_ids",
                    Value::from_vec(linked.ids().iter().map(|id| id.to_value()).collect::<Vec<_>>()),
                )
                .await?;
            action.set("linked_view_count", linked.len() as i64).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.depends('model') def _compute_model_id(self)`
    async fn _compute_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            let model = action.get("model").await?.to_string();
            let ir_model = ret_records(
                recs.model("ir.model").call("_get", &[Value::from(model.as_str())], &Object::new()).await?,
            )?;
            let value = match ir_model.len() {
                0 => null,
                _ => ir_model.ids()[0].to_value(),
            };
            action.set("model_id", value).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.onchange('model_id') def _onchange_model_id(self)`
    async fn _onchange_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            let model_id = action.recs("model_id").await?;
            let model = if model_id.is_empty() { null } else { model_id.get("model").await? };
            action.set("model", model).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.onchange('name') def _onchange_name(self)`
    async fn _onchange_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self.filtered(lambda a: not a._origin and a.name) -- only new records
        let renamed = recs
            .filtered(|action| {
                Box::pin(async move {
                    let has_name = action.get("name").await?.is_truthy();
                    Ok(action.origin().is_empty() && has_name)
                })
            })
            .await?;
        for action in renamed.iter() {
            let name = action.get("name").await?.to_string();
            // name.replace(' ', '_').lower(), then re.sub(r'[^a-z0-9_]', '', ...)
            let slug: String = name
                .replace(' ', "_")
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
                .collect();
            action.set("report_name", format!("report_name.{slug}")).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `def _search_model_id(self, operator, value)`: the search helper of the
    /// `model_id` field.
    async fn _search_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        if operators::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            // Python returns NotImplemented so the ORM retries with the
            // positive operator; the port's search-method convention has no
            // NotImplemented channel yet.
            todo!("TODO(port): ir_actions_report.py:100 returns NotImplemented (the port's calling convention cannot signal it)")
        }
        let mut models = recs.model("ir.model");
        if value.as_str().is_some() {
            // isinstance(value, str)
            let domain = Domain::condition("display_name", operator.as_str(), value.clone());
            models = models.search(&domain_value(&domain), 0, None, None).await?;
        } else if is_domain_value(&value) {
            // isinstance(value, Domain) -- the legacy list form of a domain
            models = models.search(&value, 0, None, None).await?;
        } else if operator == "any!" {
            let domain = Domain::condition("id", operator.as_str(), value.clone());
            models = models.sudo(true).search(&domain_value(&domain), 0, None, None).await?;
        } else if operator == "any" || matches!(value, Value::Int(_) | Value::Bool(_)) {
            // `operator == 'any' or isinstance(value, int)`
            let domain = Domain::condition("id", operator.as_str(), value.clone());
            models = models.search(&domain_value(&domain), 0, None, None).await?;
        } else if operator == "in" {
            let items = value.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            let domain = Domain::or_all(items.iter().filter(|item| item.is_truthy()).map(|item| {
                if matches!(item, Value::Int(_) | Value::Bool(_)) {
                    Domain::condition("id", operator.as_str(), item.clone())
                } else {
                    Domain::condition("display_name", operator.as_str(), item.clone())
                }
            }));
            models = models.search(&domain_value(&domain), 0, None, None).await?;
        }
        // Domain('model', 'in', models.mapped('model'))
        let model_names = models.mapped("model").await?;
        let domain = Domain::condition("model", "in", Value::from_vec(model_names));
        Ok(Ret::Value(domain_value(&domain)))
    }
}

odoo_orm::method! {
    /// `def _get_readable_fields(self)`
    async fn _get_readable_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let base = cx.call_super(recs, args, kwargs).await?;
        let mut names: Vec<Value> = match ret_value(base)? {
            Value::Array(items) => items,
            Value::Null => Vec::new(),
            _ => return Err(OdooError::internal("_get_readable_fields did not return a set")),
        };
        // these two are not real fields of ir.actions.report but are
        // expected in the route /report/<converter>/<reportname> and must
        // not be removed by clean_action; the last one is used by the
        // frontend later on.
        for name in ["report_name", "report_type", "target", "context", "data", "close_on_report_download", "domain"] {
            if !names.iter().any(|n| n.as_str() == Some(name)) {
                names.push(Value::from(name));
            }
        }
        Ok(Ret::Value(Value::from_vec(names)))
    }
}

odoo_orm::method! {
    /// `def associated_view(self)`: used in the ir.actions.report form view in
    /// order to search naively after the view(s) used in the rendering.
    async fn associated_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let linked_views = recs.recs("linked_view_ids").await?;
        linked_views.call("_get_records_action", &[], &Object::new()).await
    }
}

odoo_orm::method! {
    /// `def create_action(self)`: create a contextual action for each report.
    async fn create_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for report in recs.iter() {
            let model = report.get("model").await?.to_string();
            let ir_model = ret_records(
                recs.model("ir.model").call("_get", &[Value::from(model.as_str())], &Object::new()).await?,
            )?;
            let binding_id = match ir_model.len() {
                0 => null,
                _ => ir_model.ids()[0].to_value(),
            };
            report.write(vals! {"binding_model_id": binding_id, "binding_type": "report"}).await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `def unlink_action(self)`: remove the contextual actions created for
    /// the reports.
    async fn unlink_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.check_access("write").await?;
        recs.filtered_field("binding_model_id")
            .await?
            .write(vals! {"binding_model_id": null})
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `def retrieve_attachment(self, record)`: retrieve an attachment for a
    /// specific record.
    ///
    /// :param record: The record owning of the attachment.
    /// :return: A recordset of length <=1 or None
    async fn retrieve_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record: Value = p.get("record", null)?;
        p.done()?;
        // `record` is a recordset in Python; the port takes its id and browses
        // it on the report's model.
        let record_id = record.to_i64().ok_or_else(|| {
            OdooError::internal(format!(
                "retrieve_attachment expects a record id, got {}",
                record.type_name()
            ))
        })?;
        let record = recs.model(&recs.get("model").await?.to_string()).browse(record_id);
        let attachment = recs.get("attachment").await?;
        let attachment_name = if attachment.is_truthy() {
            let expr = attachment.as_str().ok_or_else(|| {
                OdooError::internal("safe_eval expects a str for the attachment expression")
            })?;
            eval_object_expr(expr, &record).await?
        } else {
            v!("")
        };
        if !attachment_name.is_truthy() {
            return Ok(Ret::None);
        }
        let domain = v!([
            v!(["name", "=", attachment_name]),
            v!(["res_model", "=", recs.get("model").await?]),
            v!(["res_id", "=", record.id()?.to_value()]),
        ]);
        let found = recs.model("ir.attachment").search(&domain, 0, Some(1), None).await?;
        Ok(found.into())
    }
}

odoo_orm::method! {
    /// `@api.model def get_pdf_engine_state(self, engine_name)`: the state of
    /// the pdf engine: install, ok, upgrade, workers or broken.
    ///
    /// ```text
    /// - ok: A binary was found with a recent version.
    /// - upgrade: The binary is an older version.
    /// - workers: Not enough workers found to perform the pdf rendering process (< 2 workers).
    /// - broken: A binary was found but not responding.
    /// - install: Starting state.
    /// ```
    ///
    /// :param engine_name: The engine to test
    async fn get_pdf_engine_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _engine_name: String = p.get("engine_name", String::new())?;
        p.done()?;
        // The probing of the engine binaries is done by the engine addons;
        // the base implementation always returns 'install'.
        Ok(Ret::Value(v!("install")))
    }
}

odoo_orm::method! {
    /// `def get_paperformat(self)`
    async fn get_paperformat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let paperformat = recs.recs("paperformat_id").await?;
        if !paperformat.is_empty() {
            return Ok(paperformat.into());
        }
        let company = recs.env().company().await?;
        Ok(company.recs("paperformat_id").await?.into())
    }
}

odoo_orm::method! {
    /// `def get_paperformat_by_xmlid(self, xml_id)`
    async fn get_paperformat_by_xmlid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xml_id: String = p.get("xml_id", String::new())?;
        p.done()?;
        if !xml_id.is_empty() {
            // self.env.ref(xml_id) -- raises when the xml id does not resolve
            let record = recs
                .env()
                .ref_(&xml_id, true)
                .await?
                .ok_or_else(|| OdooError::internal(format!("No record found for unique ID {xml_id}")))?;
            return record.call("get_paperformat", &[], &Object::new()).await;
        }
        let company = recs.env().company().await?;
        Ok(company.recs("paperformat_id").await?.into())
    }
}

odoo_orm::method! {
    /// `def _get_layout(self)`
    async fn _get_layout(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        match recs.env().ref_("web.minimal_layout", false).await? {
            Some(layout) => Ok(layout.into()),
            // Python's env.ref(..., raise_if_not_found=False) gives an empty recordset
            None => Ok(recs.model("ir.ui.view").browse(()).into()),
        }
    }
}

odoo_orm::method! {
    /// `def _get_report_url(self, layout=None)`
    async fn _get_report_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let layout: Option<Value> = p.opt("layout")?;
        p.done()?;
        if layout.as_ref().is_some_and(|layout| !layout.is_null()) {
            // Python passes the layout recordset; a recordset cannot cross the
            // calling convention, so only the None default can arrive here.
            todo!("TODO(port): ir_actions_report.py:194 passes a layout recordset to _get_report_url (Value cannot carry a recordset)")
        }
        Ok(Ret::Value(report_url_of(recs, None).await?.into()))
    }
}

odoo_orm::method! {
    /// `def _prepare_html(self, html, report_model=False)`: divide and recreate
    /// the header/footer html by merging all found in html.
    ///
    /// The bodies are extracted and added to a list. Then, extract the
    /// specific_paperformat_args. The idea is to put all headers/footers
    /// together. Then, we will use a javascript trick (see minimal_layout
    /// template) to set the right header/footer during the processing of
    /// wkhtmltopdf. This allows the computation of multiple reports in a
    /// single call to wkhtmltopdf.
    async fn _prepare_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let html: String = p.get("html", String::new())?;
        let report_model: Value = p.get("report_model", v!(false))?;
        p.done()?;

        // Return empty dictionary if 'web.minimal_layout' not found.
        let layout = get_layout_of(recs).await?;
        if layout.is_empty() {
            return Ok(Ret::Value(v!({})));
        }
        let base_url = report_url_of(recs, Some(&layout)).await?;
        // `self.xml_id` (the xml id of the report action)
        let report_xml_id = match recs.call("get_external_id", &[], &Object::new()).await? {
            Ret::Value(Value::Object(map)) => map.values().next().cloned().unwrap_or(null),
            _ => null,
        };
        let debug = recs.env().context().get("debug").cloned().unwrap_or(null);

        // Everything below is pure DOM work: the parsed tree may not be held
        // across an `.await` (it is not Send), so every database call happens
        // before the parse.

        // lxml.html.fromstring(html, parser=HTMLParser(encoding='utf-8')); the
        // port parses the markup as strict XML (sxd-document) -- the HTML
        // leniency of lxml (unclosed tags, named entities) is a deviation
        // listed in the status file.
        let tree = XmlTree::parse_str(&html)?;
        let root = tree
            .root_element()
            .ok_or_else(|| OdooError::internal("the report html is empty"))?;
        let match_klass = |klass: &str| {
            format!("//div[contains(concat(' ', normalize-space(@class), ' '), ' {klass} ')]")
        };

        let header_node = XmlNode::Element(root.document().create_element("div"));
        header_node.set("id", "minimal_layout_report_headers");
        let footer_node = XmlNode::Element(root.document().create_element("div"));
        footer_node.set("id", "minimal_layout_report_footers");
        let mut bodies: Vec<Value> = Vec::new();
        let mut res_ids: Vec<Value> = Vec::new();

        // `root.xpath('//main')[0]` -- an IndexError in Python when missing
        let mut body_parent = xpath_elements(root, "//main", &[])?
            .into_iter()
            .next()
            .ok_or_else(|| OdooError::internal("list index out of range"))?;

        // Retrieve headers
        for node in xpath_elements(root, &match_klass("header"), &[])? {
            if let Some(parent) = node.getparent() {
                body_parent = parent;
            }
            if let Some(parent) = node.getparent() {
                parent.remove(&node);
            }
            header_node.append(node);
        }

        // Retrieve footers
        for node in xpath_elements(root, &match_klass("footer"), &[])? {
            if let Some(parent) = node.getparent() {
                body_parent = parent;
            }
            if let Some(parent) = node.getparent() {
                parent.remove(&node);
            }
            footer_node.append(node);
        }

        // Retrieve bodies
        for node in xpath_elements(root, &match_klass("article"), &[])? {
            // set context language to body language
            let _lang = node.get("data-oe-lang");
            // if node.get('data-oe-model') == report_model:
            //     res_ids.append(int(node.get('data-oe-id', 0)))
            // else:
            //     res_ids.append(None)
            let oe_model = node.get("data-oe-model").map(Value::from).unwrap_or(null);
            if oe_model == report_model {
                let oe_id = node.get("data-oe-id").and_then(|id| id.parse::<i64>().ok()).unwrap_or(0);
                res_ids.push(Value::from(oe_id));
            } else {
                res_ids.push(null);
            }
            // Python: `body = IrQweb._render(layout.id, {...}, raise_if_not_found=False)`
            let _body_values = v!({
                "subst": false,
                "body": tostring(&node)?,
                "base_url": base_url.as_str(),
                "report_xml_id": report_xml_id.clone(),
                "debug": debug.clone(),
            });
            todo!("TODO(port): ir_actions_report.py:239 calls ir.qweb._render (until the ir.qweb engine exists)");
        }

        if bodies.is_empty() {
            // ''.join(lxml.html.tostring(c) for c in body_parent.getchildren())
            let body: String = body_parent
                .raw_children()
                .iter()
                .map(|child| tostring(child))
                .collect::<OdooResult<Vec<_>>>()?
                .join("");
            bodies.push(Value::from(body));
        }

        // Get paperformat arguments set in the root html tag. They are prioritized over
        // paperformat-record arguments.
        let mut specific_paperformat_args = Object::new();
        for (name, value) in root.attrib() {
            if name.starts_with("data-report-") {
                specific_paperformat_args.insert(name, Value::from(value));
            }
        }

        let header = if header_node.len() > 0 {
            let _header_values = v!({
                "subst": true,
                "body": tostring(&header_node)?,
                "base_url": base_url.as_str(),
                "report_xml_id": report_xml_id.clone(),
                "debug": debug.clone(),
            });
            todo!("TODO(port): ir_actions_report.py:263 calls ir.qweb._render (until the ir.qweb engine exists)");
        } else {
            null
        };
        let footer = if footer_node.len() > 0 {
            let _footer_values = v!({
                "subst": true,
                "body": tostring(&footer_node)?,
                "base_url": base_url.as_str(),
                "report_xml_id": report_xml_id,
                "debug": debug,
            });
            todo!("TODO(port): ir_actions_report.py:270 calls ir.qweb._render (until the ir.qweb engine exists)");
        } else {
            null
        };

        Ok(Ret::Value(Value::Tuple(vec![
            Value::from_vec(bodies),
            Value::from_vec(res_ids),
            header,
            footer,
            Value::Object(specific_paperformat_args),
        ])))
    }
}

odoo_orm::method! {
    /// `@api.model def _get_report_from_name(self, report_name)`: get the first
    /// record of ir.actions.report having the ``report_name`` as value for the
    /// field report_name.
    async fn _get_report_from_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_name: String = p.get("report_name", String::new())?;
        p.done()?;
        let conditions = v!([v!(["report_name", "=", report_name])]);
        let context_value = ret_value(
            recs.model("res.users").call("context_get", &[], &Object::new()).await?,
        )?;
        let context = context_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("context_get did not return a dict"))?;
        let report = recs
            .model("ir.actions.report")
            .with_context(context)
            .sudo(true)
            .search(&conditions, 0, Some(1), None)
            .await?;
        Ok(report.into())
    }
}

odoo_orm::method! {
    /// `@api.model def _get_report(self, report_ref)`: get the report (with
    /// sudo) from a reference.
    ///
    /// :param report_ref: can be one of
    ///
    /// ```text
    ///     - ir.actions.report id
    ///     - ir.actions.report record
    ///     - ir.model.data reference to ir.actions.report
    ///     - ir.actions.report report_name
    /// ```
    async fn _get_report(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", null)?;
        p.done()?;
        let report_sudo = recs.model("ir.actions.report").sudo(true);
        match &report_ref {
            // `isinstance(report_ref, int)` (bool is an int in Python)
            value if matches!(value, Value::Int(_) | Value::Bool(_)) => {
                let id = value
                    .to_i64()
                    .ok_or_else(|| OdooError::internal(format!("invalid report id {value}")))?;
                Ok(report_sudo.browse(id).into())
            }
            Value::Str(report_name) => {
                let report = report_sudo
                    .search(&v!([v!(["report_name", "=", report_name])]), 0, Some(1), None)
                    .await?;
                if !report.is_empty() {
                    return Ok(report.into());
                }
                // self.env.ref(report_ref) -- raises when the xml id does not exist
                match recs.env().ref_(report_name, true).await? {
                    Some(report) => {
                        if report.model_name() != "ir.actions.report" {
                            return Err(OdooError::internal(format!(
                                "Fetching report {report_name:?}: type {}, expected ir.actions.report",
                                report.model_name(),
                            )));
                        }
                        Ok(report.sudo(true).into())
                    }
                    // unreachable through ref_(raise_if_not_found=True); kept
                    // for the shape of the Python source
                    None => {
                        Err(OdooError::internal(format!("Fetching report {report_name:?}: report not found")))
                    }
                }
            }
            // Python also accepts the report recordset itself; a recordset
            // cannot cross the calling convention (see the status file).
            _ => Err(OdooError::internal(format!(
                "Fetching report {}: report not found",
                report_ref.py_repr()
            ))),
        }
    }
}

odoo_orm::method! {
    /// `@api.model def barcode(self, barcode_type, value, **kwargs)`
    async fn barcode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let barcode_type: String = p.get("barcode_type", String::new())?;
        let value: String = p.get("value", String::new())?;
        // `**kwargs` -- every keyword the defaults table does not know stays in
        // `kwargs`; `barcode_options` reads it directly.
        let _rest = p.remaining();
        p.done()?;
        let (barcode_type, options) = barcode_options(&barcode_type, &value, kwargs)?;
        let mask = options.get("mask").cloned().unwrap_or(null);

        let mask_name = mask.as_str().unwrap_or_default().to_string();
        let mask_to_apply = if mask.is_truthy() {
            let available = ret_value(recs.call("get_available_barcode_masks", &[], &Object::new()).await?)?;
            available.get(&mask_name).cloned()
        } else {
            None
        };
        if mask_to_apply.is_some() {
            // Python applies `mask_to_apply(width, height, barcode)`; masks
            // are functions returned by the hook, which `Value` cannot carry
            // (the base hook returns no mask).
            todo!("TODO(port): ir_actions_report.py:375 applies a barcode mask function (Value cannot carry a function)")
        }

        // `cache = self.env.cr.cache.setdefault('ir_actions_report_barcode', LRU(256))`:
        // the port keys the rendered image into the cursor cache (an LRU
        // object cannot be a Value); the 256-entry cap is dropped (see the
        // status file).
        let cache_key = format!(
            "ir_actions_report_barcode\u{0}{barcode_type}\u{0}{value}\u{0}{}\u{0}{mask_name}",
            scriptsafe.dumps(&Value::Object(options.clone())),
        );
        let cached = recs
            .env()
            .cr()
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&cache_key)
            .cloned();
        if let Some(png) = cached {
            return Ok(Ret::Value(png));
        }
        // Python wraps the drawing in `try/except (ValueError, AttributeError)`
        // with a fallback to Code128 and specific messages; the drawing has no
        // error channel until the reportlab equivalent exists (it panics).
        let mut drawing_options = options.clone();
        drawing_options.insert("value".into(), Value::from(value.as_str()));
        drawing_options.insert("format".into(), v!("png"));
        let png = createBarcodeDrawing(&barcode_type, &Value::Object(drawing_options));
        recs.env()
            .cr()
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(cache_key, png.clone());
        Ok(Ret::Value(png))
    }
}

odoo_orm::method! {
    /// `@api.model def get_available_barcode_masks(self)`: hook for extension.
    ///
    /// This function returns the available QR-code masks, in the form of a
    /// list of (code, mask_function) elements, where code is a string
    /// identifying the mask uniquely, and mask_function is a function
    /// returning a reportlab Drawing object with the result of the mask, and
    /// taking as parameters:
    ///
    /// ```text
    ///     - width of the QR-code, in pixels
    ///     - height of the QR-code, in pixels
    ///     - reportlab Drawing object containing the barcode to apply the mask on
    /// ```
    async fn get_available_barcode_masks(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!({})))
    }
}

odoo_orm::method! {
    /// `def _render_template(self, template, values=None)`: allow to render a
    /// QWeb template python-side. This function returns the 'ir.ui.view'
    /// render but embellish it with some variables/methods used in reports.
    ///
    /// :param values: additional methods/variables used in the rendering
    /// :returns: html representation of the template
    /// :rtype: bytes
    async fn _render_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template: String = p.get("template", String::new())?;
        let values: Value = p.get("values", v!({}))?;
        p.done()?;
        // Python updates `values` with `time`, a `context_timestamp` lambda,
        // the `user` and `res_company` recordsets and `web_base_url`, then
        // renders through `ir.ui.view._render_template`. The callables and
        // recordsets cannot be `Value`s; the whole render waits for the
        // ir.qweb engine.
        let _ = (&template, &values, recs.env().uid());
        todo!("TODO(port): ir_actions_report.py:422 renders the template with ir.ui.view._render_template (until the ir.qweb engine exists)")
    }
}

odoo_orm::method! {
    /// `def _handle_merge_pdfs_error(self, error=None, error_stream=None)`
    async fn _handle_merge_pdfs_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _error: Option<Value> = p.opt("error")?;
        let _error_stream: Option<Value> = p.opt("error_stream")?;
        p.done()?;
        Err(OdooError::user("Odoo is unable to merge the generated PDFs."))
    }
}

odoo_orm::method! {
    /// `@api.model def _merge_pdfs(self, streams, handle_error=None)`
    async fn _merge_pdfs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let streams: Vec<Value> = p.get("streams", Vec::new())?;
        let handle_error: Option<Value> = p.opt("handle_error")?;
        p.done()?;
        if handle_error.is_some() {
            // Python receives a callback; `Value` cannot carry a function
            todo!("TODO(port): ir_actions_report.py:428 passes a handle_error callback to _merge_pdfs (Value cannot carry a function)")
        }
        let mut bytes: Vec<&[u8]> = Vec::with_capacity(streams.len());
        for stream in &streams {
            bytes.push(stream.as_binary().ok_or_else(|| {
                OdooError::internal(format!("a pdf stream is expected, got {}", stream.type_name()))
            })?);
        }
        let merged = merge_pdfs_streams(&bytes, None)?;
        Ok(Ret::Value(Value::binary(merged)))
    }
}

odoo_orm::method! {
    /// `def _render_qweb_pdf_prepare_streams(self, report_ref, data, res_ids=None)`
    async fn _render_qweb_pdf_prepare_streams(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", null)?;
        let mut data: Object = match p.opt::<Value>("data")? {
            Some(data) if data.is_truthy() => data
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("data must be a dict"))?,
            _ => Object::new(),
        };
        let res_ids_param: Option<Vec<i64>> = p.opt("res_ids")?;
        p.done()?;
        let res_ids = res_ids_param.unwrap_or_default();
        data.entry("report_type".to_string()).or_insert(v!("pdf"));

        // access the report details with sudo() but evaluation context as current user
        let report_sudo = ret_records(recs.call("_get_report", &[report_ref.clone()], &Object::new()).await?)?;
        let has_duplicated_ids = !res_ids.is_empty() && res_ids.len() != {
            let unique: std::collections::HashSet<i64> = res_ids.iter().copied().collect();
            unique.len()
        };

        let mut collected_streams: Vec<(Value, CollectedStream)> = Vec::new();

        // Fetch the existing attachments from the database for later use.
        // Reload the stream from the attachment in case of 'attachment_use'.
        if !res_ids.is_empty() {
            let report_model = report_sudo.get("model").await?.to_string();
            let records = recs.env().model(&report_model).browse(res_ids.clone());
            for record in records.iter() {
                let res_id = record.id()?.to_value();
                if collected_streams.iter().any(|(key, _)| *key == res_id) {
                    continue;
                }

                let mut stream = None;
                let mut attachment = None;
                let attachment_flag = report_sudo.get("attachment").await?.is_truthy();
                let no_attachment_ctx = recs
                    .env()
                    .context()
                    .get("report_pdf_no_attachment")
                    .is_some_and(Value::is_truthy);
                if !has_duplicated_ids && attachment_flag && !no_attachment_ctx {
                    // report_sudo.retrieve_attachment(record)
                    let found = recs.call("retrieve_attachment", &[res_id.clone()], &Object::new()).await?;
                    let found = match found {
                        Ret::Records(found) if !found.is_empty() => Some(found),
                        _ => None,
                    };
                    if let Some(found) = found {
                        attachment = found.id().ok().map(|id| match id {
                            Id::Db(id) => id,
                            Id::New(_) => 0,
                        });
                        // Extract the stream from the attachment.
                        let attachment_use = report_sudo.get("attachment_use").await?.is_truthy();
                        if attachment.is_some() && attachment_use {
                            let raw = found.get("raw").await?;
                            if let Value::Binary(bytes) = raw {
                                stream = Some(bytes.clone());
                            }
                            // Ensure the stream can be saved in Image.
                            let mimetype = found.get("mimetype").await?.to_string();
                            if mimetype.starts_with("image") {
                                // Python: `Image.open(stream).convert("RGB").save(new_stream, format="pdf")`
                                // -- the image-to-pdf conversion needs PIL; no Rust
                                // equivalent is wired for it yet.
                                todo!("TODO(port): ir_actions_report.py:478 converts an image attachment to pdf with PIL (no PIL equivalent)")
                            }
                        }
                    }
                }

                collected_streams.push((res_id, CollectedStream { stream, attachment }));
            }
        }

        // Call the defined PDF engine to generate the missing streams.
        let res_ids_wo_stream: Vec<Value> = collected_streams
            .iter()
            .filter(|(_, entry)| entry.stream.is_none())
            .map(|(key, _)| key.clone())
            .collect();
        let all_res_ids_wo_stream = if has_duplicated_ids {
            Value::from_vec(res_ids.iter().map(|id| Value::from(*id)).collect::<Vec<_>>())
        } else {
            Value::from_vec(res_ids_wo_stream.clone())
        };

        let engine_name = get_pdf_engine_of(recs, Some(&report_sudo), "wkhtmltopdf").await?;
        if engine_name == "html" {
            // PDF generation is not setup

            // Disable the debug mode in the PDF rendering in order to not split the
            // assets bundle into separated files to load. This is done because of
            // an issue in wkhtmltopdf failing to load the CSS/Javascript resources
            // in time.
            // Without this, the header/footer of the reports randomly disappear
            // because the resources files are not loaded in time.
            // https://github.com/wkhtmltopdf/wkhtmltopdf/issues/2083
            data.entry("debug".to_string()).or_insert(Value::Bool(false));
            let html = ret_value(
                recs.with_context(vals! {"debug": false})
                    .call(
                        "_render_qweb_html",
                        &[report_ref.clone(), all_res_ids_wo_stream],
                        &vals! {"data": Value::Object(data)},
                    )
                    .await?,
            )?;
            return Ok(Ret::Value(html.idx(0).cloned().unwrap_or(null)));
        }

        let is_pdf_engine_required = res_ids.is_empty() || !res_ids_wo_stream.is_empty();
        if is_pdf_engine_required {
            let engine_state = ret_value(
                recs.call("get_pdf_engine_state", &[Value::from(engine_name.as_str())], &Object::new())
                    .await?,
            )?
            .to_string();
            if engine_state == "install" {
                // pdf engine is not installed
                // the call should be catched before (cf /report/get_pdf_engine_state) but
                // if get_pdf is called manually (email template), the check could be
                // bypassed
                return Err(OdooError::user(
                    "Unable to find the pdf engine on this system. The PDF can not be created.",
                ));
            } else if engine_state == "broken" {
                // pdf engine is installed but not working
                return Err(OdooError::user("The pdf engine on this system is not working."));
            } else if engine_state == "workers" {
                // the pdf engine is installed but not enough workers are available
                return Err(OdooError::user(
                    "Not enough workers to generate the PDF. Please try another engine or upgrade your setup.",
                ));
            }

            // Disable the debug mode in the PDF rendering in order to not split the assets bundle
            // into separated files to load. This is done because of an issue in wkhtmltopdf
            // failing to load the CSS/Javascript resources in time.
            // Without this, the header/footer of the reports randomly disappear
            // because the resources files are not loaded in time.
            // https://github.com/wkhtmltopdf/wkhtmltopdf/issues/2083
            data.entry("debug".to_string()).or_insert(Value::Bool(false));
            let html = ret_value(
                recs.with_context(vals! {"debug": false})
                    .call(
                        "_render_qweb_html",
                        &[report_ref.clone(), all_res_ids_wo_stream],
                        &vals! {"data": Value::Object(data)},
                    )
                    .await?,
            )?;
            let html = html.idx(0).cloned().unwrap_or(null);

            let landscape = recs.env().context().get("landscape").cloned().unwrap_or(null);
            let rendered = ret_value(
                recs.call(
                    "_run_pdf_engine",
                    &[Value::from(engine_name.as_str()), html],
                    &vals! {"report_ref": report_ref.clone(), "landscape": landscape},
                )
                .await?,
            )?;
            // `(pdf_content, html_ids)`
            let rendered_pair = rendered
                .as_slice()
                .map(<[Value]>::to_vec)
                .ok_or_else(|| OdooError::internal("_run_pdf_engine did not return a pair"))?;
            let pdf_content = rendered_pair
                .first()
                .and_then(Value::as_binary)
                .map(<[u8]>::to_vec)
                .unwrap_or_default();
            let html_ids = rendered_pair
                .get(1)
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();

            let attachment_flag = report_sudo.get("attachment").await?.is_truthy();
            // `set(res_ids_wo_stream) != set(html_ids)`
            let same_ids = res_ids_wo_stream.len() == html_ids.len()
                && html_ids.iter().all(|id| res_ids_wo_stream.contains(id));
            if !has_duplicated_ids && attachment_flag && !same_ids {
                return Err(OdooError::user(format!(
                    "Report template \u{201c}{}\u{201d} has an issue, please contact your administrator. \n\n\
                     Cannot separate file to save as attachment because the report's template does not contain the \
                     attributes 'data-oe-model' and 'data-oe-id' as part of the div with 'article' classname.",
                    report_sudo.get("name").await?,
                )));
            }
            let pdf_content_stream = Some(pdf_content);
            // Printing a PDF report without any records. The content could be returned directly.
            if has_duplicated_ids || res_ids.is_empty() {
                return Ok(Ret::Value(collected_streams_value(&[(
                    Value::Bool(false),
                    CollectedStream { stream: pdf_content_stream, attachment: None },
                )])));
            }

            // Split the pdf for each record using the PDF outlines.

            // Only one record: append the whole PDF.
            if res_ids_wo_stream.len() == 1 {
                if let Some((_, entry)) =
                    collected_streams.iter_mut().find(|(key, _)| *key == res_ids_wo_stream[0])
                {
                    entry.stream = pdf_content_stream;
                }
                return Ok(Ret::Value(collected_streams_value(&collected_streams)));
            }

            // In case of multiple docs, we need to split the pdf according the records.
            // In the simplest case of 1 res_id == 1 page, we use the PDFReader to print the
            // pages one by one.
            let html_ids_wo_none: Vec<&Value> = html_ids.iter().filter(|id| id.is_truthy()).collect();
            let reader = PdfReader::new(pdf_content_stream.as_deref().unwrap_or_default())?;
            if reader.page_count() == res_ids_wo_stream.len() {
                for (page_index, page_id) in reader.pages().into_iter().enumerate() {
                    let mut attachment_writer = PdfFileWriter::new()?;
                    attachment_writer.add_page(&reader, page_id)?;
                    let stream = attachment_writer.write_stream()?;
                    if let Some((_, entry)) =
                        collected_streams.iter_mut().find(|(key, _)| *key == res_ids_wo_stream[page_index])
                    {
                        entry.stream = Some(stream);
                    }
                }
                return Ok(Ret::Value(collected_streams_value(&collected_streams)));
            }

            // In cases where the number of res_ids != the number of pages,
            // we split the pdf based on top outlines computed by wkhtmltopdf.
            // An outline is a <h?> html tag found on the document. To retrieve this table,
            // we look on the pdf structure using pypdf to compute the outlines_pages from
            // the top level heading in /Outlines.
            let same_wo_stream = html_ids_wo_none.len() == res_ids_wo_stream.len()
                && html_ids_wo_none.iter().all(|id| res_ids_wo_stream.contains(*id));
            if res_ids_wo_stream.len() > 1 && same_wo_stream {
                // `root = reader.trailer['/Root']`, the '/Outlines' walk -- the
                // port's PdfReader exposes no outlines.
                todo!("TODO(port): ir_actions_report.py:582 splits the pdf on the /Outlines of the trailer (PdfReader does not expose the pdf trailer yet)");
            }
            collected_streams.push((
                Value::Bool(false),
                CollectedStream { stream: pdf_content_stream, attachment: None },
            ));
        }

        Ok(Ret::Value(collected_streams_value(&collected_streams)))
    }
}

odoo_orm::method! {
    /// `def _prepare_pdf_report_attachment_vals_list(self, report, streams)`:
    /// hook to prepare attachment values needed for attachments creation
    /// during the pdf report generation.
    ///
    /// :param report: The report (with sudo) from a reference report_ref.
    /// :param streams: Dict of streams for each report containing the pdf content and existing attachments.
    /// :return: attachment values list needed for attachments creation.
    async fn _prepare_pdf_report_attachment_vals_list(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report", null)?;
        let streams_value: Value = p.get("streams", null)?;
        p.done()?;
        // Python receives the report recordset; the port takes a report
        // reference and resolves it (see the status file).
        let report = ret_records(recs.call("_get_report", &[report_ref], &Object::new()).await?)?;
        let streams = collected_streams_from_value(&streams_value)?;

        let mut attachment_vals_list: Vec<Value> = Vec::new();
        let report_model = report.get("model").await?.to_string();
        let attachment_expr = report.get("attachment").await?.to_string();
        for (res_id, stream_data) in &streams {
            // An attachment already exists.
            if stream_data.attachment.is_some() {
                continue;
            }

            // if res_id is false
            // we are unable to fetch the record, it won't be saved as we can't split the documents unambiguously
            let record_id = res_id.to_i64().unwrap_or(0);
            if record_id == 0 || stream_data.stream.is_none() {
                log::warn!(
                    target: LOGGER,
                    "These documents were not saved as an attachment because the template of {} doesn't \
                     have any headers seperating different instances of it. If you want it saved,please \
                     print the documents separately",
                    report.get("report_name").await?,
                );
                continue;
            }
            let record = recs.env().model(&report_model).browse(record_id);
            let attachment_name = eval_object_expr(&attachment_expr, &record).await?;

            // Unable to compute a name for the attachment.
            if !attachment_name.is_truthy() {
                continue;
            }

            attachment_vals_list.push(v!({
                "name": attachment_name,
                "raw": Value::binary(stream_data.stream.clone().unwrap_or_default()),
                "res_model": report_model.as_str(),
                "res_id": record_id,
                "type": "binary",
            }));
        }
        Ok(Ret::Value(Value::from_vec(attachment_vals_list)))
    }
}

odoo_orm::method! {
    /// `def _pre_render_qweb_pdf(self, report_ref, res_ids=None, data=None)`
    async fn _pre_render_qweb_pdf(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", null)?;
        let res_ids: Value = p.get("res_ids", null)?;
        let mut data: Object = match p.opt::<Value>("data")? {
            Some(data) if data.is_truthy() => data
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("data must be a dict"))?,
            _ => Object::new(),
        };
        p.done()?;
        // `if isinstance(res_ids, int): res_ids = [res_ids]`
        let res_ids = match res_ids {
            Value::Int(_) => v!([res_ids]),
            other => other,
        };
        data.entry("report_type".to_string()).or_insert(v!("pdf"));
        // In case of test environment without enough workers to perform calls to wkhtmltopdf,
        // fallback to render_html.
        let force_rendering = recs
            .env()
            .context()
            .get("force_report_rendering")
            .is_some_and(Value::is_truthy);
        // `(modules.module.current_test or tools.config['test_enable'])`
        let in_tests = current_test_flag() || odoo::config::config().test_enable;
        if in_tests && !force_rendering {
            return recs
                .call(
                    "_render_qweb_html",
                    &[report_ref, res_ids],
                    &vals! {"data": Value::Object(data)},
                )
                .await;
        }

        let recs = recs.with_context(vals! {"webp_as_jpg": true});
        let collected_streams = recs
            .call(
                "_render_qweb_pdf_prepare_streams",
                &[report_ref, Value::Object(data)],
                &vals! {"res_ids": res_ids},
            )
            .await?;
        Ok(Ret::Value(v!([ret_value(collected_streams)?, "pdf"])))
    }
}

odoo_orm::method! {
    /// `def _render_qweb_pdf(self, report_ref, res_ids=None, data=None)`
    async fn _render_qweb_pdf(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", null)?;
        let res_ids_param: Value = p.get("res_ids", null)?;
        let mut data: Object = match p.opt::<Value>("data")? {
            Some(data) if data.is_truthy() => data
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("data must be a dict"))?,
            _ => Object::new(),
        };
        p.done()?;
        // `if isinstance(res_ids, int): res_ids = [res_ids]`
        let res_ids = match res_ids_param {
            Value::Int(_) => v!([res_ids_param]),
            other => other,
        };
        data.entry("report_type".to_string()).or_insert(v!("pdf"));

        let pre_rendered = ret_value(
            recs.call(
                "_pre_render_qweb_pdf",
                &[report_ref.clone(), res_ids.clone()],
                &vals! {"data": Value::Object(data)},
            )
            .await?,
        )?;
        // `(collected_streams, report_type)`
        let pre_pair = pre_rendered
            .as_slice()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("_pre_render_qweb_pdf did not return a pair"))?;
        let collected_streams = collected_streams_from_value(&pre_pair.first().cloned().unwrap_or(null))?;
        let report_type = pre_pair.get(1).map(Value::to_string).unwrap_or_default();
        if report_type != "pdf" {
            return Ok(Ret::Value(Value::Tuple(vec![
                pre_pair.first().cloned().unwrap_or(null),
                pre_pair.get(1).cloned().unwrap_or(null),
            ])));
        }

        let res_id_list = res_ids.to_ids().unwrap_or_default();
        let has_duplicated_ids = !res_id_list.is_empty() && res_id_list.len() != {
            let unique: std::collections::HashSet<i64> = res_id_list.iter().copied().collect();
            unique.len()
        };

        // access the report details with sudo() but keep evaluation context as current user
        let report_sudo = ret_records(recs.call("_get_report", &[report_ref.clone()], &Object::new()).await?)?;

        // Generate the ir.attachment if needed.
        let attachment_flag = report_sudo.get("attachment").await?.is_truthy();
        let no_attachment_ctx = recs
            .env()
            .context()
            .get("report_pdf_no_attachment")
            .is_some_and(Value::is_truthy);
        if !has_duplicated_ids && attachment_flag && !no_attachment_ctx {
            let attachment_vals = ret_value(
                recs.call(
                    "_prepare_pdf_report_attachment_vals_list",
                    &[report_ref.clone(), collected_streams_value(&collected_streams)],
                    &Object::new(),
                )
                .await?,
            )?;
            let attachment_vals = attachment_vals.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            if !attachment_vals.is_empty() {
                let attachment_names = attachment_vals
                    .iter()
                    .map(|vals| vals.get("name").map(Value::to_string).unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join(", ");
                let created = recs
                    .model("ir.attachment")
                    .call("create", &[Value::from_vec(attachment_vals)], &Object::new())
                    .await;
                match created {
                    Err(OdooError::AccessError(_)) => {
                        log::info!(
                            target: LOGGER,
                            "Cannot save PDF report attachments for user {}",
                            recs.env().user().get("display_name").await?,
                        );
                    }
                    Err(error) => return Err(error),
                    Ok(_) => {
                        log::info!(
                            target: LOGGER,
                            "The PDF documents {} are now saved in the database",
                            attachment_names,
                        );
                    }
                }
            }
        }

        // `stream_to_ids = {v['stream']: k for k, v in collected_streams.items() if v['stream']}`:
        // the port keeps the key of each stream in order instead of keying by
        // stream identity.
        let streams_to_merge: Vec<Vec<u8>> = collected_streams
            .iter()
            .filter_map(|(_, entry)| entry.stream.clone())
            .collect();
        let stream_keys: Vec<Value> = collected_streams
            .iter()
            .filter(|(_, entry)| entry.stream.is_some())
            .map(|(key, _)| key.clone())
            .collect();
        let mut error_record_ids: Vec<Value> = Vec::new();

        let pdf_content = if streams_to_merge.len() == 1 {
            streams_to_merge[0].clone()
        } else {
            let mut handle = |index: usize| {
                if let Some(key) = stream_keys.get(index) {
                    error_record_ids.push(key.clone());
                }
            };
            let refs: Vec<&[u8]> = streams_to_merge.iter().map(|stream| stream.as_slice()).collect();
            merge_pdfs_streams(&refs, Some(&mut handle))?
        };

        if !error_record_ids.is_empty() {
            let mut action = vals! {
                "type": "ir.actions.act_window",
                "name": "Problematic record(s)",
                "res_model": report_sudo.get("model").await?,
                "domain": Value::from_vec([v!(["id", "in", Value::from_vec(error_record_ids.clone())])]),
                "views": v!([v!([false, "list"]), v!([false, "form"])]),
            };
            let num_errors = error_record_ids.len();
            if num_errors == 1 {
                action.insert("views".into(), v!([v!([false, "form"])]));
                action.insert("res_id".into(), error_record_ids[0].clone());
            }
            return Err(OdooError::RedirectWarning {
                message: format!(
                    "Odoo is unable to merge the generated PDFs because of {num_errors} corrupted file(s)",
                ),
                action: Value::Object(action),
                button_text: "View Problematic Record(s)".to_string(),
                additional_context: null,
            });
        }

        // `for stream in streams_to_merge: stream.close()` -- nothing to close.

        if !res_id_list.is_empty() {
            log::info!(
                target: LOGGER,
                "The PDF report has been generated for model: {}, records {:?}.",
                report_sudo.get("model").await?,
                res_id_list,
            );
        }

        Ok(Ret::Value(Value::Tuple(vec![Value::binary(pdf_content), v!("pdf")])))
    }
}

odoo_orm::method! {
    /// `@api.model def _render_qweb_text(self, report_ref, docids, data=None)`
    async fn _render_qweb_text(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", null)?;
        let docids: Value = p.get("docids", null)?;
        let mut data: Object = match p.opt::<Value>("data")? {
            Some(data) if data.is_truthy() => data
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("data must be a dict"))?,
            _ => Object::new(),
        };
        p.done()?;
        data.entry("report_type".to_string()).or_insert(v!("text"));
        let rendering_context = recs
            .call(
                "_get_rendering_context",
                &[report_ref.clone(), docids],
                &vals! {"data": Value::Object(data)},
            )
            .await?;
        let report = ret_records(recs.call("_get_report", &[report_ref], &Object::new()).await?)?;
        let report_name = report.get("report_name").await?.to_string();
        let text = ret_value(
            recs.call("_render_template", &[Value::from(report_name.as_str())], &vals! {
                "values": ret_value(rendering_context)?,
            })
            .await?,
        )?;
        Ok(Ret::Value(Value::Tuple(vec![text, v!("text")])))
    }
}

odoo_orm::method! {
    /// `@api.model def _render_qweb_html(self, report_ref, docids, data=None)`
    async fn _render_qweb_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", null)?;
        let docids: Value = p.get("docids", null)?;
        let mut data: Object = match p.opt::<Value>("data")? {
            Some(data) if data.is_truthy() => data
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("data must be a dict"))?,
            _ => Object::new(),
        };
        p.done()?;
        data.entry("report_type".to_string()).or_insert(v!("html"));
        let rendering_context = recs
            .call(
                "_get_rendering_context",
                &[report_ref.clone(), docids],
                &vals! {"data": Value::Object(data)},
            )
            .await?;
        let report = ret_records(recs.call("_get_report", &[report_ref], &Object::new()).await?)?;
        let report_name = report.get("report_name").await?.to_string();
        let html = ret_value(
            recs.call("_render_template", &[Value::from(report_name.as_str())], &vals! {
                "values": ret_value(rendering_context)?,
            })
            .await?,
        )?;
        Ok(Ret::Value(Value::Tuple(vec![html, v!("html")])))
    }
}

odoo_orm::method! {
    /// `def _get_rendering_context_model(self, report)`: the custom rendering
    /// model of a report, when the report uses one. Python returns the model
    /// class; the port returns its name (a class is not a `Value`).
    async fn _get_rendering_context_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report", null)?;
        p.done()?;
        // Python receives the report recordset; the port takes a report
        // reference and resolves it (see the status file).
        let report = ret_records(recs.call("_get_report", &[report_ref], &Object::new()).await?)?;
        match rendering_context_model_name(recs, &report).await? {
            Some(name) => Ok(Ret::Value(Value::from(name))),
            None => Ok(Ret::None),
        }
    }
}

odoo_orm::method! {
    /// `def _get_rendering_context(self, report, docids, data)`: if the report
    /// is using a custom model to render its html, we must use it. Otherwise,
    /// fallback on the generic html rendering.
    async fn _get_rendering_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report", null)?;
        let docids: Value = p.get("docids", null)?;
        let data: Value = p.get("data", null)?;
        p.done()?;
        // Python receives the report recordset; the port takes a report
        // reference and resolves it (see the status file).
        let report = ret_records(recs.call("_get_report", &[report_ref], &Object::new()).await?)?;
        let report_model_name = rendering_context_model_name(recs, &report).await?;

        let mut data: Object = match data {
            data if data.is_truthy() => data
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("data must be a dict"))?,
            _ => Object::new(),
        };

        if let Some(report_model_name) = report_model_name {
            let updated = ret_object(
                recs.model(&report_model_name)
                    .call(
                        "_get_report_values",
                        &[Value::from_vec(
                            ids_of(&docids).into_iter().map(Value::from).collect::<Vec<_>>(),
                        )],
                        &vals! {"data": Value::Object(data.clone())},
                    )
                    .await?,
            )?;
            for (key, value) in updated {
                data.insert(key, value);
            }
        } else {
            let report_model = report.get("model").await?.to_string();
            let docs = recs.env().model(&report_model).browse(ids_of(&docids));
            data.insert(
                "doc_ids".into(),
                Value::from_vec(ids_of(&docids).into_iter().map(Value::from).collect::<Vec<_>>()),
            );
            data.insert("doc_model".into(), Value::from(report_model.as_str()));
            // Python stores the `docs` recordset in the context; `Value`
            // cannot carry one, so the ids are stored (see the status file).
            data.insert(
                "docs".into(),
                Value::from_vec(docs.ids().iter().map(|id| id.to_value()).collect::<Vec<_>>()),
            );
        }
        // `data['is_html_empty'] = is_html_empty` -- a function value; `Value`
        // cannot carry one (dropped, see the status file).
        Ok(Ret::Value(Value::Object(data)))
    }
}

odoo_orm::method! {
    /// `def _get_pdf_engine(self, report=None, default_engine='wkhtmltopdf')`:
    /// resolve the PDF engine name from report settings and db's fallback.
    ///
    /// This helper is shared by modules that manually call low-level PDF
    /// rendering methods and still use account reports.
    async fn _get_pdf_engine(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report: Option<Value> = p.opt("report")?;
        let default_engine: String = p.get("default_engine", "wkhtmltopdf".to_string())?;
        p.done()?;
        if report.as_ref().is_some_and(|report| !report.is_null()) {
            // Python receives the report recordset; a recordset cannot cross
            // the calling convention (see the status file).
            todo!("TODO(port): ir_actions_report.py:788 passes a report recordset to _get_pdf_engine (Value cannot carry a recordset)")
        }
        Ok(Ret::Value(get_pdf_engine_of(recs, None, &default_engine).await?.into()))
    }
}

odoo_orm::method! {
    /// `def _run_image_engine(self, engine_name, bodies, width, height, image_format="jpg")`:
    /// render an image using a PDF engine.
    ///
    /// :param engine_name: the name of the image rendering engine to use
    /// :param bodies: valid html documents as strings
    /// :param width: width in pixels
    /// :param height: height in pixels
    /// :param image_format: format of the image (usually jpg or png)
    async fn _run_image_engine(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _engine_name: String = p.get("engine_name", String::new())?;
        let _bodies: Vec<Value> = p.get("bodies", Vec::new())?;
        let _width: i64 = p.get("width", 0)?;
        let _height: i64 = p.get("height", 0)?;
        let _image_format: String = p.get("image_format", "jpg".to_string())?;
        p.done()?;
        // e = NotImplementedError("No image rendering engine installed"); raise e
        Err(OdooError::internal("No image rendering engine installed"))
    }
}

odoo_orm::method! {
    /// `@api.model def _run_pdf_engine(self, engine_name, html, report_ref=False,
    /// landscape=False, **kwargs)`: render the HTML using the associated PDF
    /// engine.
    ///
    /// :param engine_name: The name of the pdf engine to use.
    /// :param html: The html to convert to pdf.
    /// :param report_ref: The report reference (opt.).
    /// :param landscape: If the pdf should be in landscape mode (opt.).
    /// :param kwargs: Additional arguments to pass to the pdf engine. (e.g. page size, margins, etc.)
    /// :return: a tuple of (pdf, html_ids) where pdf is the generated pdf content and html ids to separate the
    ///     pdf content.
    async fn _run_pdf_engine(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let engine_name: String = p.get("engine_name", String::new())?;
        let _html: String = p.get("html", String::new())?;
        let _report_ref: Value = p.get("report_ref", v!(false))?;
        let _landscape: bool = p.get("landscape", false)?;
        let _rest = p.remaining();
        p.done()?;
        // If we reach here it means no module handled the pdf rendering with
        // the given engine_name (the engine addons override this method).
        Err(OdooError::internal(format!("Unknown PDF engine: {engine_name}")))
    }
}

odoo_orm::method! {
    /// `@api.model def _run_pdf_engine_without_processing(self, engine_name,
    /// bodies, report_ref=False, *, header=None, footer=None, landscape=False,
    /// specific_paperformat_args=None, **kwargs)`
    async fn _run_pdf_engine_without_processing(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let engine_name: String = p.get("engine_name", String::new())?;
        let _bodies: Vec<Value> = p.get("bodies", Vec::new())?;
        let _report_ref: Value = p.get("report_ref", v!(false))?;
        let _header: Option<String> = p.opt("header")?;
        let _footer: Option<String> = p.opt("footer")?;
        let _landscape: bool = p.get("landscape", false)?;
        let _specific_paperformat_args: Option<Object> = p.opt("specific_paperformat_args")?;
        let _rest = p.remaining();
        p.done()?;
        // If we reach here it means no module handled the pdf rendering with
        // the given engine_name (the engine addons override this method).
        Err(OdooError::internal(format!("Unknown PDF engine: {engine_name}")))
    }
}

odoo_orm::method! {
    /// `@api.model def _render(self, report_ref, res_ids, data=None)`
    async fn _render(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", null)?;
        let res_ids: Value = p.get("res_ids", null)?;
        let data: Value = p.get("data", null)?;
        p.done()?;
        let report = ret_records(recs.call("_get_report", &[report_ref.clone()], &Object::new()).await?)?;
        let report_type = report.get("report_type").await?.to_string().to_lowercase().replace('-', "_");
        let render_func = format!("_render_{report_type}");
        // `render_func = getattr(self, '_render_' + report_type, None)` -- None
        // when the method does not exist
        if recs.class().method_chain(&render_func).map(|chain| chain.is_empty()).unwrap_or(true) {
            return Ok(Ret::None);
        }
        recs.call(&render_func, &[report_ref, res_ids], &vals! {"data": data}).await
    }
}

odoo_orm::method! {
    /// `def report_action(self, docids, data=None, config=True)`: return an
    /// action of type ir.actions.report.
    ///
    /// :param docids: id/ids/browse record of the records to print (if not used, pass an empty list)
    /// :param data:
    /// :param bool config:
    /// :rtype: bytes
    async fn report_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let docids: Value = p.get("docids", null)?;
        let data: Value = p.get("data", null)?;
        let config: bool = p.get("config", true)?;
        p.done()?;
        let mut context = recs.env().context().clone();
        if docids.is_truthy() {
            // Python also accepts a recordset (its ids are used); a recordset
            // cannot cross the calling convention.
            let active_ids = match &docids {
                Value::Array(items) => Value::from_vec(items.clone()),
                Value::Int(_) | Value::Bool(_) => v!([docids]),
                other => other.clone(),
            };
            context.insert("active_ids".into(), active_ids);
        }

        let report_action = vals! {
            "context": Value::Object(context),
            "data": data,
            "type": "ir.actions.report",
            "report_name": recs.get("report_name").await?,
            "report_type": recs.get("report_type").await?,
            "name": recs.get("name").await?,
        };

        let discard_logo_check = recs
            .env()
            .context()
            .get("discard_logo_check")
            .is_some_and(Value::is_truthy);
        let company = recs.env().company().await?;
        let has_layout = !company.recs("external_report_layout_id").await?.is_empty();
        if recs.env().is_admin().await? && !has_layout && config && !discard_logo_check {
            return recs
                .call("_action_configure_external_report_layout", &[Value::Object(report_action)], &Object::new())
                .await;
        }

        Ok(Ret::Value(Value::Object(report_action)))
    }
}

odoo_orm::method! {
    /// `def _action_configure_external_report_layout(self, report_action,
    /// xml_id="web.action_base_document_layout_configurator")`
    async fn _action_configure_external_report_layout(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_action: Object = p
            .get::<Value>("report_action", v!({}))?
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("report_action must be a dict"))?;
        let xml_id: String = p.get("xml_id", "web.action_base_document_layout_configurator".to_string())?;
        p.done()?;
        let mut action = ret_object(
            recs.model("ir.actions.actions")
                .call("_for_xml_id", &[Value::from(xml_id.as_str())], &Object::new())
                .await?,
        )?;
        // `py_ctx = json.loads(action.get('context', {}))` -- a non-str context
        // is a TypeError in Python.
        let context = action.get("context").cloned().unwrap_or(null);
        let mut py_ctx = match context.as_str() {
            Some(context) => scriptsafe
                .loads(context)?
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("json.loads did not return a dict"))?,
            None => return Err(OdooError::internal("json.loads expects a str for the action context")),
        };
        let mut report_action = report_action;
        report_action.insert("close_on_report_download".into(), Value::Bool(true));
        py_ctx.insert("report_action".into(), Value::Object(report_action));
        action.insert("context".into(), Value::Object(py_ctx));
        Ok(Ret::Value(Value::Object(action)))
    }
}

odoo_orm::method! {
    /// `def get_valid_action_reports(self, model, record_ids)`: return the list
    /// of ids of actions for which the domain is satisfied by at least one
    /// record in record_ids.
    ///
    /// :param model: the model of the records to validate
    /// :param record_ids: list of ids of records to validate
    async fn get_valid_action_reports(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let record_ids: Vec<i64> = p.get("record_ids", Vec::new())?;
        p.done()?;
        let records = recs.env().model(&model).browse(record_ids);
        let actions_with_domain = recs.filtered_field("domain").await?;
        // actions without domain are always valid
        let mut valid_action_report_ids: Vec<Id> = recs.difference(&actions_with_domain)?.ids().to_vec();
        for action in actions_with_domain.iter() {
            let domain_text = action.get("domain").await?.to_string();
            // `literal_eval(action.domain)`
            let domain_value = const_eval(&domain_text)?;
            let domain = Domain::new(&domain_value)?;
            if !records.filtered_domain(&domain).await?.is_empty() {
                valid_action_report_ids.push(action.id()?);
            }
        }
        Ok(Ret::Value(Value::from_vec(
            valid_action_report_ids.iter().map(|id| id.to_value()).collect::<Vec<_>>(),
        )))
    }
}

odoo_orm::method! {
    /// `@api.model def _prepare_local_attachments(self, attachments)`
    async fn _prepare_local_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        // Python receives a list of ir.attachment recordsets; the port takes
        // their ids (see the status file).
        let attachment_ids: Vec<i64> = p.get("attachments", Vec::new())?;
        p.done()?;
        let attachments = recs.model("ir.attachment").browse(attachment_ids);
        for attachment in attachments.iter() {
            let is_remote =
                ret_value(attachment.call("_is_remote_source", &[], &Object::new()).await?)?.is_truthy();
            if is_remote {
                let migrated = attachment.call("_migrate_remote_to_local", &[], &Object::new()).await;
                if let Err(error) = migrated {
                    // Python catches (ValidationError, requests.exceptions.RequestException);
                    // the port has no distinct network-error variant.
                    if matches!(error, OdooError::ValidationError(_)) {
                        log::error!(
                            target: LOGGER,
                            "Failed to migrate attachment {} to local: {}",
                            attachment.id().map(|id| id.to_value()).unwrap_or(null),
                            error,
                        );
                    } else {
                        return Err(error);
                    }
                }
            }
        }
        // attachments.filtered(lambda a: not a._is_remote_source())
        let local = attachments
            .filtered(|attachment| {
                Box::pin(async move {
                    let is_remote = ret_value(
                        attachment.call("_is_remote_source", &[], &Object::new()).await?,
                    )?
                    .is_truthy();
                    Ok(!is_remote)
                })
            })
            .await?;
        Ok(local.into())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::{Id, NewId};
    use odoo_orm::method::MethodCtx;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    // A minimal `block_on` (the unit crate has no async dev-dependency; every
    /// awaited call in these tests completes without ever yielding).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        fn noop(_: *const ()) {}
        static VTABLE: RawWakerVTable =
            RawWakerVTable::new(|data| RawWaker::new(data, &VTABLE), noop, noop, noop);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    // A stub method returning `true`.
    odoo_orm::method! {
        async fn stub_is_admin_true(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let p = Params::new(args, kwargs);
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(Value::Bool(true)))
        }
    }

    // A stub method returning `false`.
    odoo_orm::method! {
        async fn stub_is_admin_false(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let p = Params::new(args, kwargs);
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(Value::Bool(false)))
        }
    }

    // `ir.config_parameter.get_str` stand-in: no parameter is set.
    odoo_orm::method! {
        async fn stub_get_str(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _key: String = p.get("key", String::new())?;
            let _rest = p.remaining();
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!("")))
        }
    }

    // `ir.model.data._xmlid_to_res_model_res_id` stand-in: no xml id resolves.
    odoo_orm::method! {
        async fn stub_xmlid_lookup(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _xml_id: String = p.get("xml_id", String::new())?;
            let _rest = p.remaining();
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!(["", 0])))
        }
    }

    // `report.*._get_report_values` stand-in: a marker in the context.
    odoo_orm::method! {
        async fn stub_get_report_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _docids: Vec<i64> = p.get("docids", Vec::new())?;
            let _rest = p.remaining();
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!({"from_report_model": true})))
        }
    }

    // `ir.actions.actions._for_xml_id` stand-in: a minimal action whose
    // context is a JSON string, like the data files.
    odoo_orm::method! {
        async fn stub_for_xml_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let xml_id: String = p.get("xml_id", String::new())?;
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!({"name": xml_id, "context": "{}", "type": "ir.actions.act_window"})))
        }
    }

    // `ir.default._get_model_defaults` stand-in: no defaults are set.
    odoo_orm::method! {
        async fn stub_empty_object(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _model_name: String = p.get("model_name", String::new())?;
            let _rest = p.remaining();
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!({})))
        }
    }

    // `ir.default._evaluate_condition_with_fallback` stand-in: no fallback.
    odoo_orm::method! {
        async fn stub_false(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _rest = p.remaining();
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(Value::Bool(false)))
        }
    }

    // The base `_get_readable_fields` of the chain, for the union test.
    odoo_orm::method! {
        async fn stub_readable_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let p = Params::new(args, kwargs);
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!(["name", "target"])))
        }
    }

    // Install the base method chains on a fixture class, like the registry
    // composition does (`field_set` and friends call `check_access` & co.).
    fn with_base_methods(mut class: ModelClass) -> ModelClass {
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            match chains.iter_mut().find(|(name, _)| *name == method.name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    // Give the fixture fields their model name (the registry setup does it);
    // the field machinery resolves `field.model_name` in the registry.
    fn with_model_name(mut class: ModelClass, model: &str) -> ModelClass {
        for field in class.fields.values_mut() {
            if field.model_name.is_empty() {
                field.model_name = model.to_string();
            }
        }
        class
    }

    // A registry with `ir.actions.report` (this unit's fields and methods)
    // and the stub models the tested methods navigate through.
    // `admin` wires `_is_admin` on the res.users stub; `with_report_model`
    // registers the `report.test.report` rendering model.
    fn test_registry(admin: bool, with_report_model: bool) -> Registry {
        let mut registry = Registry::init("test_db_report", Vec::new());

        let mut class = ModelClass::new("ir.actions.report", ModelMeta::new("ir.actions.report"));
        class.fields.insert("id".into(), FieldDef::id());
        // `name` comes from `ir.actions.actions` at composition; the fixture
        // needs it because no parent model is registered here.
        class.fields.insert("name".into(), FieldDef::char("name"));
        for field in ModelDef::fields(&IrActionsReport) {
            class.fields.insert(field.name.clone(), field);
        }
        let mut class = with_base_methods(class);
        for method in ModelDef::methods(&IrActionsReport) {
            class.methods.insert(
                method.name.to_string(),
                Arc::new(MethodChain::from_methods([method])),
            );
        }
        registry.set_model("ir.actions.report", Arc::new(with_model_name(class, "ir.actions.report")));

        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        users.fields.insert("company_id".into(), FieldDef::many2one("company_id", "res.company"));
        let mut users = with_base_methods(users);
        users.methods.insert(
            "_is_admin".into(),
            Arc::new(MethodChain::from_methods([Method::new(
                "_is_admin",
                if admin { stub_is_admin_true } else { stub_is_admin_false },
            )])),
        );
        registry.set_model("res.users", Arc::new(with_model_name(users, "res.users")));

        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), FieldDef::id());
        company.fields.insert(
            "external_report_layout_id".into(),
            FieldDef::many2one("external_report_layout_id", "ir.ui.view"),
        );
        company
            .fields
            .insert("paperformat_id".into(), FieldDef::many2one("paperformat_id", "report.paperformat"));
        registry.set_model("res.company", Arc::new(with_model_name(with_base_methods(company), "res.company")));

        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("id".into(), FieldDef::id());
        partner.fields.insert("name".into(), FieldDef::char("name"));
        registry.set_model("res.partner", Arc::new(with_model_name(with_base_methods(partner), "res.partner")));

        let mut paperformat = ModelClass::new("report.paperformat", ModelMeta::new("report.paperformat"));
        paperformat.fields.insert("id".into(), FieldDef::id());
        registry.set_model("report.paperformat", Arc::new(with_model_name(with_base_methods(paperformat), "report.paperformat")));

        // classes the tested methods navigate through, no fields but id
        for name in ["ir.ui.view", "ir.attachment"] {
            let mut stub = ModelClass::new(name, ModelMeta::new(name));
            stub.fields.insert("id".into(), FieldDef::id());
            registry.set_model(name, Arc::new(with_model_name(with_base_methods(stub), name)));
        }

        // ir.actions.actions with `_for_xml_id`
        let mut actions = ModelClass::new("ir.actions.actions", ModelMeta::new("ir.actions.actions"));
        actions.fields.insert("id".into(), FieldDef::id());
        let mut actions = with_base_methods(actions);
        actions.methods.insert(
            "_for_xml_id".into(),
            Arc::new(MethodChain::from_methods([Method::new("_for_xml_id", stub_for_xml_id)])),
        );
        registry.set_model("ir.actions.actions", Arc::new(with_model_name(actions, "ir.actions.actions")));

        // ir.model.data: no xml id resolves
        let mut data = ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"));
        data.fields.insert("id".into(), FieldDef::id());
        let mut data = with_base_methods(data);
        data.methods.insert(
            "_xmlid_to_res_model_res_id".into(),
            Arc::new(MethodChain::from_methods([Method::new(
                "_xmlid_to_res_model_res_id",
                stub_xmlid_lookup,
            )])),
        );
        registry.set_model("ir.model.data", Arc::new(with_model_name(data, "ir.model.data")));

        // ir.config_parameter: no parameter is set
        let mut parameters = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        parameters.fields.insert("id".into(), FieldDef::id());
        let mut parameters = with_base_methods(parameters);
        parameters.methods.insert(
            "get_str".into(),
            Arc::new(MethodChain::from_methods([Method::new("get_str", stub_get_str)])),
        );
        registry.set_model("ir.config_parameter", Arc::new(with_model_name(parameters, "ir.config_parameter")));

        // ir.default: empty defaults, no condition fallback -- the record-cache
        // fetch paths consult it, and the condition-to-SQL of a query looks it
        // up in the registry even when nothing is company-dependent
        let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
        ir_default.fields.insert("id".into(), FieldDef::id());
        let mut ir_default = with_base_methods(ir_default);
        ir_default.methods.insert(
            "_get_model_defaults".into(),
            Arc::new(MethodChain::from_methods([Method::new("_get_model_defaults", stub_empty_object)])),
        );
        ir_default.methods.insert(
            "_evaluate_condition_with_fallback".into(),
            Arc::new(MethodChain::from_methods([Method::new(
                "_evaluate_condition_with_fallback",
                stub_false,
            )])),
        );
        registry.set_model("ir.default", Arc::new(with_model_name(ir_default, "ir.default")));

        // the custom rendering model of a report
        if with_report_model {
            let mut report_model =
                ModelClass::new("report.test.report", ModelMeta::new("report.test.report"));
            report_model.fields.insert("id".into(), FieldDef::id());
            let mut report_model = with_base_methods(report_model);
            report_model.methods.insert(
                "_get_report_values".into(),
                Arc::new(MethodChain::from_methods([Method::new(
                    "_get_report_values",
                    stub_get_report_values,
                )])),
            );
            registry.set_model("report.test.report", Arc::new(with_model_name(report_model, "report.test.report")))
        }

        registry
    }

    // A detached environment on [`test_registry`] and the `ir.actions.report`
    /// class of the registry.
    fn test_env(admin: bool, with_report_model: bool) -> (Environment, Arc<ModelClass>) {
        let registry = Arc::new(test_registry(admin, with_report_model));
        let env = Environment::detached(Arc::clone(&registry));
        let class = registry.get_model("ir.actions.report").expect("fixture model");
        (env, class)
    }

    // Run a method function of this model directly, as the most-derived (and
    /// only) implementation of its chain.
    async fn call(
        recs: &Records,
        name: &'static str,
        func: odoo_orm::method::MethodFn,
        args: &[Value],
        kwargs: &Object,
    ) -> OdooResult<Ret> {
        let chain = Arc::new(MethodChain::from_methods([Method::new(name, func)]));
        let mut cx = MethodCtx::new(chain, 0);
        func(recs, args, kwargs, &mut cx).await
    }

    // Call a registered method of the fixture model by name.
    async fn call_by_name(recs: &Records, name: &str, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
        let chain = Arc::clone(recs.class().method_chain(name).expect("fixture method"));
        let func = chain.get(0).expect("non-empty chain").func;
        let mut cx = MethodCtx::new(chain, 0);
        func(recs, args, kwargs, &mut cx).await
    }

    // Put a field value in the shared record cache directly: `recs.set` on a
    // real record goes through `write()` and the cursor, which the detached
    // environment has no database for.
    async fn seed_cache(env: &Environment, model: &str, id: i64, field: &str, value: Value) {
        let field = env
            .registry()
            .get_model(model)
            .expect("fixture model")
            .get_field(field)
            .expect("fixture field")
            .clone();
        env.cache()
            .set(&env.model(model).browse(id), &field, value, false)
            .await
            .unwrap();
    }

    // A minimal one-page PDF with the given text, with correct xref offsets.
    fn minimal_pdf(text: &str) -> Vec<u8> {
        let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_string(),
            format!("<< /Length {} >>\nstream\n{}\nendstream", stream.len(), stream),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", index + 1, object).as_bytes());
        }
        let xref_pos = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for offset in &offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
                objects.len() + 1,
                xref_pos
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn test_get_report_browses_by_id() {
        block_on(async {
            let (env, class) = test_env(false, false);
            let recs = Records::new(env, class, ());
            // `report_ref=5`: browse(5) with sudo
            let report = ret_records(
                call_by_name(&recs, "_get_report", &[v!(5)], &Object::new()).await.unwrap(),
            )
            .unwrap();
            assert_eq!(report.model_name(), "ir.actions.report");
            assert_eq!(report.ids(), &[Id::Db(5)]);
            assert!(report.env().su());
            // `report_ref=True` is an int in Python (bool is an int subclass)
            let report = ret_records(
                call_by_name(&recs, "_get_report", &[v!(true)], &Object::new()).await.unwrap(),
            )
            .unwrap();
            assert_eq!(report.ids(), &[Id::Db(1)]);
            // a non-id, non-str ref is a ValueError in Python
            let err = call_by_name(&recs, "_get_report", &[null], &Object::new()).await.unwrap_err();
            assert!(err.to_string().contains("report not found"), "{err}");
        })
    }

    #[test]
    fn test_onchange_name_builds_the_technical_name() {
        block_on(async {
            let (env, class) = test_env(false, false);
            // a new record (no origin): the name is turned into a report_name
            let recs = Records::new(env.clone(), class.clone(), vec![Id::New(NewId::new())]);
            recs.set("name", "My Report 2!").await.unwrap();
            call(&recs, "_onchange_name", _onchange_name, &[], &Object::new()).await.unwrap();
            assert_eq!(recs.get("report_name").await.unwrap().as_str(), Some("report_name.my_report_2"));

            // a real record keeps its report_name (Python filters on `not a._origin`)
            let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
            seed_cache(&env, "ir.actions.report", 1, "name", v!("My Report 2!")).await;
            seed_cache(&env, "ir.actions.report", 1, "report_name", v!("report_name.kept")).await;
            call(&recs, "_onchange_name", _onchange_name, &[], &Object::new()).await.unwrap();
            assert_eq!(recs.get("report_name").await.unwrap().as_str(), Some("report_name.kept"));
        })
    }

    #[test]
    fn test_get_pdf_engine_from_report_type_and_config() {
        block_on(async {
            let (env, class) = test_env(false, false);
            let recs = Records::new(env.clone(), class.clone(), vec![Id::Db(1)]);
            let report = Records::new(env.clone(), class, vec![Id::Db(1)]);
            // `qweb-pdf-<engine>`: the engine is taken from the report type
            seed_cache(&env, "ir.actions.report", 1, "report_type", v!("qweb-pdf-weasy")).await;
            assert_eq!(get_pdf_engine_of(&recs, Some(&report), "wkhtmltopdf").await.unwrap(), "weasy");
            // `qweb-pdf` (no explicit engine): the config fallback is empty, the
            // value falls back to 'html', then to the default engine
            seed_cache(&env, "ir.actions.report", 1, "report_type", v!("qweb-pdf")).await;
            assert_eq!(
                get_pdf_engine_of(&recs, Some(&report), "wkhtmltopdf").await.unwrap(),
                "wkhtmltopdf"
            );
            // no report at all: the config path, then the default engine
            assert_eq!(get_pdf_engine_of(&recs, None, "wkhtmltopdf").await.unwrap(), "wkhtmltopdf");
            assert_eq!(get_pdf_engine_of(&recs, None, "weasy").await.unwrap(), "weasy");
        })
    }

    #[test]
    fn test_barcode_options_defaults_and_conversions() {
        // the defaults of the Python table
        let (kind, options) = barcode_options("Code128", "123", &Object::new()).unwrap();
        assert_eq!(kind, "Code128");
        assert_eq!(options.get("width").and_then(Value::as_i64), Some(600));
        assert_eq!(options.get("height").and_then(Value::as_i64), Some(100));
        assert_eq!(options.get("quiet").and_then(Value::as_bool), Some(true));
        assert_eq!(options.get("humanReadable").and_then(Value::as_bool), Some(false));
        assert_eq!(options.get("barBorder").and_then(Value::as_i64), Some(4));
        assert_eq!(options.get("barLevel").and_then(Value::as_str), Some("L"));
        assert!(!options.contains_key("fontName"));

        // overrides; controller values arrive as strings and validators coerce
        let kwargs = vals! {"width": "200", "height": 50, "humanreadable": 1, "barLevel": "M"};
        let (_, options) = barcode_options("Code128", "123", &kwargs).unwrap();
        assert_eq!(options.get("width").and_then(Value::as_i64), Some(200));
        assert_eq!(options.get("height").and_then(Value::as_i64), Some(50));
        assert_eq!(options.get("humanReadable").and_then(Value::as_bool), Some(true));
        assert_eq!(options.get("fontName").and_then(Value::as_str), Some("Courier"));
        assert_eq!(options.get("barLevel").and_then(Value::as_str), Some("M"));
        // an invalid level falls back on 'L'
        let kwargs = vals! {"barLevel": "X"};
        let (_, options) = barcode_options("Code128", "123", &kwargs).unwrap();
        assert_eq!(options.get("barLevel").and_then(Value::as_str), Some("L"));

        // UPCA with 11 or 12 digits becomes EAN13 with a leading zero, but the
        // zero-padded value fails the EAN13 encoding check ('0'-prefixed), so
        // the type ends up as Code128 -- like in Python
        let (kind, _) = barcode_options("UPCA", "03600029145", &Object::new()).unwrap();
        assert_eq!(kind, "Code128");
        let (kind, _) = barcode_options("UPCA", "036000291452", &Object::new()).unwrap();
        assert_eq!(kind, "Code128");
        // 13 digits keep their value
        let (kind, _) = barcode_options("UPCA", "4006381333931", &Object::new()).unwrap();
        assert_eq!(kind, "EAN13");

        // auto: the length guesses the symbology
        assert_eq!(barcode_options("auto", "96385074", &Object::new()).unwrap().0, "EAN8");
        assert_eq!(barcode_options("auto", "4006381333931", &Object::new()).unwrap().0, "EAN13");
        assert_eq!(barcode_options("auto", "123", &Object::new()).unwrap().0, "Code128");

        // QR: quiet=false removes the border
        let kwargs = vals! {"quiet": 0};
        let (_, options) = barcode_options("QR", "odoorocks", &kwargs).unwrap();
        assert_eq!(options.get("barBorder").and_then(Value::as_i64), Some(0));

        // a badly encoded EAN8 becomes Code128 (the drawing would mismatch)
        let (kind, _) = barcode_options("EAN8", "1111111", &Object::new()).unwrap();
        assert_eq!(kind, "Code128");
        // a correctly encoded EAN13 is kept
        let (kind, _) = barcode_options("EAN13", "4006381333931", &Object::new()).unwrap();
        assert_eq!(kind, "EAN13");
    }

    #[test]
    fn test_barcode_too_large_is_refused() {
        block_on(async {
            let (env, class) = test_env(false, false);
            let recs = Records::new(env, class, ());
            // width * height > 1200000
            let err = call(
                &recs,
                "barcode",
                barcode,
                &[v!("Code128"), v!("123")],
                &vals! {"width": 2000, "height": 2000},
            )
            .await
            .unwrap_err();
            assert!(err.to_string().contains("Barcode too large"), "{err}");
            // max(width, height) > 10000
            let err = call(
                &recs,
                "barcode",
                barcode,
                &[v!("Code128"), v!("123")],
                &vals! {"width": 20000, "height": 1},
            )
            .await
            .unwrap_err();
            assert!(err.to_string().contains("Barcode too large"), "{err}");
        })
    }

    #[test]
    fn test_get_rendering_context_generic_and_report_model() {
        block_on(async {
            // without a `report.test.report` model: the generic context
            let (env, class) = test_env(false, false);
            let recs = Records::new(env.clone(), class.clone(), vec![Id::Db(1)]);
            seed_cache(&env, "ir.actions.report", 1, "report_name", v!("test.report")).await;
            seed_cache(&env, "ir.actions.report", 1, "model", v!("res.partner")).await;
            let context = ret_value(
                call(
                    &recs,
                    "_get_rendering_context",
                    _get_rendering_context,
                    &[v!(1), v!([1, 2])],
                    &vals! {"data": v!({"extra": 1})},
                )
                .await
                .unwrap(),
            )
            .unwrap();
            assert_eq!(context.get("doc_ids").and_then(Value::to_ids), Some(vec![1, 2]));
            assert_eq!(context.get("doc_model").and_then(Value::as_str), Some("res.partner"));
            assert_eq!(context.get("docs").and_then(Value::to_ids), Some(vec![1, 2]));
            assert_eq!(context.get("extra").and_then(Value::as_i64), Some(1));

            // with the `report.test.report` model registered: its
            // `_get_report_values` is merged into the context
            let (env, class) = test_env(false, true);
            let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
            seed_cache(&env, "ir.actions.report", 1, "report_name", v!("test.report")).await;
            seed_cache(&env, "ir.actions.report", 1, "model", v!("res.partner")).await;
            let context = ret_value(
                call(
                    &recs,
                    "_get_rendering_context",
                    _get_rendering_context,
                    &[v!(1), v!([3])],
                    &Object::new(),
                )
                .await
                .unwrap(),
            )
            .unwrap();
            assert_eq!(context.get("from_report_model").map(Value::is_truthy), Some(true));
            assert!(!context.contains_key("docs"), "the generic keys are not set");
        })
    }

    #[test]
    fn test_report_action_shape() {
        block_on(async {
            let (env, class) = test_env(false, false);
            // the user's company and its (empty) external layout in the shared
            // record cache, so `env.company()` needs no database; a detached
            // environment is in superuser mode, so `is_admin` is true and the
            // configurator is skipped through `config=False`
            seed_cache(&env, "res.users", env.uid(), "company_id", v!(1)).await;
            seed_cache(&env, "res.company", 1, "external_report_layout_id", v!(false)).await;
            let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
            seed_cache(&env, "ir.actions.report", 1, "report_name", v!("test.report")).await;
            seed_cache(&env, "ir.actions.report", 1, "report_type", v!("qweb-pdf")).await;
            seed_cache(&env, "ir.actions.report", 1, "name", v!("Test Report")).await;

            // the plain action dict, with active_ids added to the context
            let action = ret_value(
                call(
                    &recs,
                    "report_action",
                    report_action,
                    &[v!(5)],
                    &vals! {"data": v!({"form": 1}), "config": false},
                )
                .await
                .unwrap(),
            )
            .unwrap();
            assert_eq!(action.get("type").and_then(Value::as_str), Some("ir.actions.report"));
            assert_eq!(action.get("report_name").and_then(Value::as_str), Some("test.report"));
            assert_eq!(action.get("report_type").and_then(Value::as_str), Some("qweb-pdf"));
            assert_eq!(action.get("name").and_then(Value::as_str), Some("Test Report"));
            assert_eq!(action.get("data").and_then(|v| v.get("form")).and_then(Value::as_i64), Some(1));
            let context = action.get("context").unwrap();
            assert_eq!(context.get("active_ids").and_then(Value::to_ids), Some(vec![5]));
            // a list of docids is kept as is
            let action = ret_value(
                call(
                    &recs,
                    "report_action",
                    report_action,
                    &[v!([7, 8])],
                    &vals! {"config": false},
                )
                .await
                .unwrap(),
            )
            .unwrap();
            assert_eq!(
                action.get("context").unwrap().get("active_ids").and_then(Value::to_ids),
                Some(vec![7, 8])
            );
        })
    }

    #[test]
    fn test_report_action_routes_to_the_layout_configurator() {
        block_on(async {
            let (env, class) = test_env(true, false);
            // an empty external_report_layout_id in the (shared) record cache:
            // `not self.env.company.external_report_layout_id` is satisfied
            seed_cache(&env, "res.company", 1, "external_report_layout_id", v!(false)).await;
            let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
            seed_cache(&env, "ir.actions.report", 1, "report_name", v!("test.report")).await;
            seed_cache(&env, "ir.actions.report", 1, "report_type", v!("qweb-pdf")).await;
            seed_cache(&env, "ir.actions.report", 1, "name", v!("Test Report")).await;
            // `allowed_company_ids` keeps env.company() off the user's company_id
            let recs = recs.with_context(vals! {"allowed_company_ids": v!([1])});

            // an admin gets the configurator action with the report action
            // embedded in its context
            let action = ret_value(
                call(&recs, "report_action", report_action, &[v!(1)], &Object::new()).await.unwrap(),
            )
            .unwrap();
            assert_eq!(
                action.get("name").and_then(Value::as_str),
                Some("web.action_base_document_layout_configurator")
            );
            let context = action.get("context").unwrap();
            let embedded = context.get("report_action").unwrap();
            assert_eq!(embedded.get("type").and_then(Value::as_str), Some("ir.actions.report"));
            assert_eq!(
                embedded.get("close_on_report_download").map(Value::is_truthy),
                Some(true)
            );

            // `config=False` skips the configurator
            let action = ret_value(
                call(&recs, "report_action", report_action, &[v!(1)], &vals! {"config": false}).await.unwrap(),
            )
            .unwrap();
            assert_eq!(action.get("type").and_then(Value::as_str), Some("ir.actions.report"));
            assert_eq!(action.get("report_name").and_then(Value::as_str), Some("test.report"));
        })
    }

    #[test]
    fn test_get_readable_fields_unions_the_super_set() {
        block_on(async {
            let (env, class) = test_env(false, false);
            let recs = Records::new(env, class, ());
            // the chain: this implementation on top of a base returning a set
            let chain = Arc::new(MethodChain::from_methods([
                Method::new("_get_readable_fields", _get_readable_fields),
                Method::new("_get_readable_fields", stub_readable_fields),
            ]));
            let mut cx = MethodCtx::new(chain, 0);
            let fields = ret_value(
                _get_readable_fields(&recs, &[], &Object::new(), &mut cx).await.unwrap(),
            )
            .unwrap();
            let names: Vec<&str> = fields.as_slice().unwrap().iter().filter_map(Value::as_str).collect();
            for name in [
                "name",
                "target",
                "report_name",
                "report_type",
                "context",
                "data",
                "close_on_report_download",
                "domain",
            ] {
                assert!(names.contains(&name), "missing {name} in {names:?}");
            }
            // no duplicates
            let mut sorted = names.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), names.len());
        })
    }

    #[test]
    fn test_merge_pdfs_streams() {
        let good_1 = minimal_pdf("page one");
        let good_2 = minimal_pdf("page two");

        // both streams merge into one two-page document
        let merged = merge_pdfs_streams(&[&good_1, &good_2], None).unwrap();
        let reader = PdfReader::new(&merged).unwrap();
        assert_eq!(reader.page_count(), 2);

        // a broken stream is reported to the handler, the good one is kept
        let mut failed = Vec::new();
        let mut handle = |index: usize| failed.push(index);
        let merged = merge_pdfs_streams(&[&good_1, b"not a pdf"], Some(&mut handle)).unwrap();
        assert_eq!(failed, vec![1]);
        assert_eq!(PdfReader::new(&merged).unwrap().page_count(), 1);

        // without a handler the Python UserError is raised
        let err = merge_pdfs_streams(&[&good_1, b"not a pdf"], None).unwrap_err();
        assert!(err.is_user_error(), "{err}");
        assert!(err.to_string().contains("unable to merge the generated PDFs"), "{err}");
    }

    #[test]
    fn test_collected_streams_value_roundtrip() {
        let streams = vec![
            (v!(1), CollectedStream { stream: Some(b"pdf".to_vec()), attachment: Some(7) }),
            (Value::Bool(false), CollectedStream { stream: None, attachment: None }),
        ];
        let value = collected_streams_value(&streams);
        let parsed = collected_streams_from_value(&value).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0, v!(1));
        assert_eq!(parsed[0].1.stream.as_deref(), Some(b"pdf".as_slice()));
        assert_eq!(parsed[0].1.attachment, Some(7));
        assert_eq!(parsed[1].0, Value::Bool(false));
        assert!(parsed[1].1.stream.is_none());
    }

    #[test]
    fn test_prepare_html_returns_empty_without_layout() {
        block_on(async {
            let (env, class) = test_env(false, false);
            let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
            // no web.minimal_layout in the fixture: the Python returns {}
            let result = ret_value(
                call(&recs, "_prepare_html", _prepare_html, &[v!("<html/>")], &Object::new()).await.unwrap(),
            )
            .unwrap();
            assert!(result.as_object().is_some(), "an empty dict is returned");
        })
    }

    #[test]
    #[should_panic(expected = "until the ir.qweb engine exists")]
    fn test_render_qweb_html_reaches_the_qweb_boundary() {
        block_on(async {
            let (env, class) = test_env(false, false);
            let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
            seed_cache(&env, "ir.actions.report", 1, "report_name", v!("test.report")).await;
            seed_cache(&env, "ir.actions.report", 1, "model", v!("res.partner")).await;
            seed_cache(&env, "ir.actions.report", 1, "report_type", v!("qweb-html")).await;
            // _render dispatches on report_type; the html renderer assembles
            // the context, then _render_template waits for the ir.qweb engine.
            call_by_name(&recs, "_render_qweb_html", &[v!(1), v!([1, 2])], &Object::new())
                .await
                .unwrap();
        })
    }

    #[test]
    #[should_panic(expected = "uses modules.module.current_test")]
    fn test_pre_render_qweb_pdf_waits_for_the_test_harness_flag() {
        block_on(async {
            let (env, class) = test_env(false, false);
            let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
            call(&recs, "_pre_render_qweb_pdf", _pre_render_qweb_pdf, &[v!(1), v!([1])], &Object::new())
                .await
                .unwrap();
        })
    }

    #[test]
    fn test_run_pdf_engine_is_not_implemented() {
        block_on(async {
            let (env, class) = test_env(false, false);
            let recs = Records::new(env, class, ());
            // the base implementations raise NotImplementedError, like Python
            let err = call(
                &recs,
                "_run_pdf_engine",
                _run_pdf_engine,
                &[v!("weasy"), v!("<html/>")],
                &Object::new(),
            )
            .await
            .unwrap_err();
            assert!(err.to_string().contains("Unknown PDF engine: weasy"), "{err}");
            let err = call(
                &recs,
                "_run_image_engine",
                _run_image_engine,
                &[v!("wkhtmltopdf"), v!(["<html/>"]), v!(100), v!(100)],
                &Object::new(),
            )
            .await
            .unwrap_err();
            assert!(err.to_string().contains("No image rendering engine installed"), "{err}");
        })
    }

    #[test]
    fn test_domain_helpers() {
        // the legacy list form of a domain
        let domain = Domain::condition("model", "in", v!(["a", "b"]));
        let value = domain_value(&domain);
        let leaves = value.as_slice().unwrap();
        assert_eq!(leaves.len(), 1);
        let leaf = leaves[0].as_slice().unwrap();
        assert_eq!(leaf[0].as_str(), Some("model"));
        assert_eq!(leaf[1].as_str(), Some("in"));
        // the domain-shape detection of `_search_model_id`
        assert!(is_domain_value(&value));
        assert!(!is_domain_value(&v!("model")));
        assert!(!is_domain_value(&v!([1, 2])));
        assert!(!is_domain_value(&v!([])));
    }

    #[test]
    fn test_get_paperformat_falls_back_on_the_company() {
        block_on(async {
            let (env, class) = test_env(false, false);
            // the user's company and its (empty) paperformat, in the shared
            // record cache so `env.company()` needs no database
            seed_cache(&env, "res.users", env.uid(), "company_id", v!(1)).await;
            seed_cache(&env, "res.company", 1, "paperformat_id", v!(false)).await;
            let recs = Records::new(env.clone(), class.clone(), vec![Id::Db(1)]);
            // no paperformat_id: the empty recordset falls back on the (empty)
            // company paperformat
            let paperformat = ret_records(
                call(&recs, "get_paperformat", get_paperformat, &[], &Object::new()).await.unwrap(),
            )
            .unwrap();
            assert!(paperformat.is_empty());
            // an explicit paperformat_id wins
            seed_cache(&env, "ir.actions.report", 1, "paperformat_id", v!(42)).await;
            let paperformat = ret_records(
                call(&recs, "get_paperformat", get_paperformat, &[], &Object::new()).await.unwrap(),
            )
            .unwrap();
            assert_eq!(paperformat.model_name(), "report.paperformat");
            assert_eq!(paperformat.ids(), &[Id::Db(42)]);
        })
    }
}
