//! Port of `odoo/addons/account/models/ir_actions_report.py` (unit
//! account-mdl-decimal_precision): the `IrActionsReport` extension serving the
//! original vendor bill PDFs, guarding the master accounting reports and
//! tweaking the invoice rendering context.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;
use odoo_tools::pdf::{self as odoo_pdf, PdfAttachment};

/// `class IrActionsReport(models.Model)` (ir_actions_report.py:10):
/// `_inherit = 'ir.actions.report'`.
pub struct IrActionsReport;

impl ModelDef for IrActionsReport {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.actions.report"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // is_invoice_report = fields.Boolean(string="Invoice report", copy=True)
            FieldDef::boolean("is_invoice_report").string("Invoice report").copy(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_render_qweb_pdf_prepare_streams", render_qweb_pdf_prepare_streams),
            Method::new("_is_invoice_report", is_invoice_report_method),
            Method::new("_get_splitted_report", get_splitted_report),
            Method::new("_pre_render_qweb_pdf", pre_render_qweb_pdf),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_master_tags", unlink_except_master_tags).ondelete(false),
            Method::new("_get_rendering_context", get_rendering_context),
        ]
    }
}

// ---------------------------------------------------------------------------
// Small dynamic-call helpers
// ---------------------------------------------------------------------------

/// The `Value` of a call that must carry one (`Ret::None` reads as the falsy
/// `False`).
fn call_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a call returned.
fn call_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The ids a dynamic-call value stands for (an id, a list of ids or a falsy
/// value).
fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(db_id) => ids.push(Value::Int(db_id)),
            None => return Err(OdooError::internal("cannot pass a not-yet-saved recordset through a dynamic call")),
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

// ---------------------------------------------------------------------------
// The collected streams of `_render_qweb_pdf_prepare_streams`
// ---------------------------------------------------------------------------

/// One entry of the `collected_streams` dict: the report content and the id of
/// the attachment it came from. Python carries the attachment recordset; the
/// port carries its id (a `Value` cannot hold a recordset — the same
/// convention as the base unit porting `ir.actions.report`).
#[derive(Debug, Clone)]
struct CollectedStream {
    /// `entry['stream']`: the content bytes (`None` when none was collected).
    stream: Option<Vec<u8>>,
    /// `entry['attachment']`: the id of the attachment (`None` when there is
    /// none).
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
/// `Value::Array` of `(res_id_or_false, entry)` pairs (Python keys the dict by
/// the record ids and `False`; `Value` object keys are strings).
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
            .filter(|pair| pair.len() == 2)
            .ok_or_else(|| OdooError::internal("collected_streams entry is not a pair of two items"))?;
        streams.push((pair[0].clone(), CollectedStream::from_value(&pair[1])?));
    }
    Ok(streams)
}

/// The part of an `ir.attachment` record `pdf.to_pdf_stream` reads (`raw`,
/// `mimetype`, `name`). Python reads them off the attachment record itself;
/// the port snapshots them into this adapter implementing the `PdfAttachment`
/// trait of odoo-tools.
struct AttachmentPdf {
    raw: Option<Vec<u8>>,
    mimetype: String,
    name: String,
}

impl PdfAttachment for AttachmentPdf {
    fn raw(&self) -> Option<&[u8]> {
        self.raw.as_deref()
    }

    /// `attachment._get_pdf_raw()`: the raw bytes when the mimetype says PDF
    /// (ir_attachment.py: `_get_pdf_raw`).
    fn pdf_raw(&self) -> Option<Vec<u8>> {
        if self.mimetype.starts_with("application/pdf") {
            self.raw.clone()
        } else {
            None
        }
    }

    fn mimetype(&self) -> &str {
        &self.mimetype
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

// ---------------------------------------------------------------------------
// The methods
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_render_qweb_pdf_prepare_streams(self, report_ref, data, res_ids=None)`
    /// (ir_actions_report.py:18): custom behavior for
    /// `account.report_original_vendor_bill` — serve the original attachment
    /// of the bills instead of rendering them.
    async fn render_qweb_pdf_prepare_streams(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", Value::Null)?;
        let _data: Value = p.get("data", Value::Null)?;
        let res_ids: Option<Value> = p.opt("res_ids")?;
        p.done()?;

        // `if self._get_report(report_ref).report_name != 'account.report_original_vendor_bill':`
        let report = call_records(recs.call("_get_report", &[report_ref.clone()], &Object::new()).await?, "_get_report")?;
        if report.get("report_name").await?.to_string() != "account.report_original_vendor_bill" {
            return cx.call_super(recs, args, kwargs).await;
        }

        // `invoices = self.env['account.move'].browse(res_ids)`
        let invoices = recs.model("account.move").browse(ids_of_value(&res_ids.unwrap_or(Value::Null)));
        // `original_attachments = invoices.message_main_attachment_id`
        let original_attachments = invoices.recs("message_main_attachment_id").await?;
        if original_attachments.is_empty() {
            return Err(OdooError::user(
                "No original purchase document could be found for any of the selected purchase documents.",
            ));
        }

        // `collected_streams = OrderedDict()` keyed by the invoice ids
        let mut collected_streams: Vec<(Value, CollectedStream)> = Vec::new();
        for invoice in invoices.iter() {
            // `attachment = self._prepare_local_attachments(invoice.message_main_attachment_id.sudo())`
            let main = invoice.recs("message_main_attachment_id").await?.sudo(true);
            let attachment = call_records(
                recs.call("_prepare_local_attachments", &[rec_ids_value(&main)?], &Object::new()).await?,
                "_prepare_local_attachments",
            )?;
            // `if attachment:`
            if !attachment.is_empty() {
                // `stream = pdf.to_pdf_stream(attachment)`
                let raw = match attachment.get("raw").await? {
                    Value::Binary(bytes) => Some(bytes),
                    _ => None,
                };
                let attachment_pdf = AttachmentPdf {
                    raw,
                    mimetype: attachment.get("mimetype").await?.to_string(),
                    name: attachment.get("name").await?.to_string(),
                };
                let mut stream = odoo_pdf::to_pdf_stream(&attachment_pdf);
                // `if stream and attachment.res_model:`
                let res_model = attachment.get("res_model").await?;
                if stream.is_some() && res_model.is_truthy() {
                    // `record = self.env[attachment.res_model].browse(attachment.res_id)`
                    let record = recs.env().model(&res_model.to_string()).browse(ids_of_value(&attachment.get("res_id").await?));
                    // `try: stream = pdf.add_banner(stream, record.name or '', logo=True)`
                    let record_name = record.get("name").await?;
                    let record_name = if record_name.is_truthy() { record_name.to_string() } else { String::new() };
                    match odoo_pdf::add_banner(stream.as_deref().unwrap_or_default(), &record_name, true, None) {
                        Ok(bannered) => stream = Some(bannered),
                        // Python catches (ValueError, PdfReadError, TypeError,
                        // zlib_error, NotImplementedError, DependencyError,
                        // ArithmeticError) — every error of the port's pdf
                        // helpers is an `OdooError`
                        Err(_error) => {
                            // `record._message_log(body=_(...))`
                            let mut log_kwargs = Object::new();
                            log_kwargs.insert(
                                "body".to_string(),
                                v!("There was an error when trying to add the banner to the original PDF.\n\
                                    Please make sure the source file is valid."),
                            );
                            record.call("_message_log", &[], &log_kwargs).await?;
                        }
                    }
                }
                // `collected_streams[invoice.id] = {'stream': stream, 'attachment': attachment}`
                let invoice_id = match invoice.id()? {
                    Id::Db(id) => Value::Int(id),
                    Id::New(_) => Value::Bool(false),
                };
                collected_streams.push((
                    invoice_id,
                    CollectedStream {
                        stream,
                        attachment: attachment.ids().first().and_then(|id| id.as_i64()),
                    },
                ));
            }
        }
        Ok(Ret::Value(collected_streams_value(&collected_streams)))
    }
}

/// `self._is_invoice_report(report_ref)` (ir_actions_report.py:48) as a helper.
async fn is_invoice_report(recs: &Records, report_ref: &Value) -> OdooResult<bool> {
    let report = call_records(recs.call("_get_report", &[report_ref.clone()], &Object::new()).await?, "_get_report")?;
    Ok((report.get("is_invoice_report").await?.is_truthy()
        && report.get("model").await?.to_string() == "account.move")
        || report.get("report_name").await?.to_string() == "account.report_invoice")
}

odoo_orm::method! {
    /// `_is_invoice_report(self, report_ref)` (ir_actions_report.py:48): the
    /// reports only available for invoices.
    async fn is_invoice_report_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(Value::from(is_invoice_report(recs, &report_ref).await?)))
    }
}

odoo_orm::method! {
    /// `_get_splitted_report(self, report_ref, content, report_type)`
    /// (ir_actions_report.py:52): split the report content by record, as the
    /// dict `{res_id: bytes}` (`False` travels under the `"False"` key — a
    /// `Value` object key is a string).
    async fn get_splitted_report(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", Value::Null)?;
        let content: Value = p.get("content", Value::Null)?;
        let report_type: String = p.get("report_type", String::new())?;
        p.done()?;

        if report_type == "html" {
            // `report = self._get_report(report_ref)`
            let report = call_records(recs.call("_get_report", &[report_ref], &Object::new()).await?, "_get_report")?;
            // `bodies, res_ids, *_unused = self._prepare_html(content, report_model=report.model)`
            let mut html_kwargs = Object::new();
            html_kwargs.insert("report_model".to_string(), report.get("model").await?);
            let parts = call_value(recs.call("_prepare_html", &[content], &html_kwargs).await?, "_prepare_html")?;
            let parts = parts
                .as_slice()
                .filter(|parts| parts.len() >= 2)
                .ok_or_else(|| OdooError::internal("_prepare_html did not return its (bodies, res_ids) pair"))?
                .to_vec();
            // `{res_id: str(body).encode() for res_id, body in zip(res_ids, bodies)}`
            let bodies = parts[0].as_slice().unwrap_or_default();
            let res_ids = parts[1].as_slice().unwrap_or_default();
            let mut by_res_id = Object::new();
            for (res_id, body) in res_ids.iter().zip(bodies.iter()) {
                by_res_id.insert(res_id.to_string(), Value::binary(body.to_string().into_bytes()));
            }
            Ok(Ret::Value(Value::Object(by_res_id)))
        } else if report_type == "pdf" {
            // `pdf_dict = {res_id: stream['stream'].getvalue() for ...}` — the
            // port's streams are plain byte buffers (a `BytesIO.close()` is
            // dropping the buffer)
            let mut pdf_dict = Object::new();
            for (res_id, entry) in collected_streams_from_value(&content)? {
                let bytes = entry.stream.unwrap_or_default();
                pdf_dict.insert(res_id.to_string(), Value::binary(bytes));
            }
            Ok(Ret::Value(Value::Object(pdf_dict)))
        } else {
            // Python falls through, implicitly returning None
            Ok(Ret::None)
        }
    }
}

odoo_orm::method! {
    /// `_pre_render_qweb_pdf(self, report_ref, res_ids=None, data=None)`
    /// (ir_actions_report.py:63): check for reports only available for
    /// invoices, and append the `display_name_in_footer` context data.
    async fn pre_render_qweb_pdf(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_ref: Value = p.get("report_ref", Value::Null)?;
        let res_ids: Option<Value> = p.opt("res_ids")?;
        let data_arg: Option<Value> = p.opt("data")?;
        p.done()?;

        if is_invoice_report(recs, &report_ref).await? {
            // `invoices = self.env['account.move'].browse(res_ids)`
            let invoices = recs.model("account.move").browse(ids_of_value(res_ids.as_ref().unwrap_or(&Value::Null)));
            // Render in the company of the invoices (e.g. for the paper
            // format and the layout): `self = self.with_company(invoices.company_id)`
            let companies = invoices.recs("company_id").await?;
            let bound = if companies.len() == 1 {
                let company = companies.iter().next().unwrap_or_else(|| recs.browse(()));
                recs.with_company(&company).await?
            } else {
                recs.clone()
            };
            // `self.env['ir.config_parameter'].sudo().get_str('account.display_name_in_footer')`
            let display_name_in_footer = call_value(
                bound
                    .model("ir.config_parameter")
                    .sudo(true)
                    .call("get_str", &[v!("account.display_name_in_footer")], &Object::new())
                    .await?,
                "ir.config_parameter.get_str",
            )?
            .is_truthy();
            // `if self.env['ir.config_parameter'].sudo().get_str(
            //     'account.display_name_in_footer'): data = data and dict(data) or {};
            //     data.update({'display_name_in_footer': True})`
            let data = if display_name_in_footer {
                let mut data = match data_arg {
                    Some(data) if data.is_truthy() => data
                        .as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("data must be a dict"))?,
                    _ => Object::new(),
                };
                data.insert("display_name_in_footer".to_string(), v!(true));
                Value::Object(data)
            } else {
                // the original `data` passes through unchanged
                data_arg.unwrap_or(Value::Null)
            };
            // `if any(x.move_type == 'entry' for x in invoices):`
            for invoice in invoices.iter() {
                if invoice.get("move_type").await?.to_string() == "entry" {
                    return Err(OdooError::user("Only invoices could be printed."));
                }
            }
            // `super()._pre_render_qweb_pdf(report_ref, res_ids=res_ids, data=data)`
            let mut super_kwargs = Object::new();
            super_kwargs.insert("res_ids".to_string(), res_ids.clone().unwrap_or(Value::Null));
            super_kwargs.insert("data".to_string(), data);
            return cx.call_super(&bound, &[report_ref], &super_kwargs).await;
        }

        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_unlink_except_master_tags(self)` (ir_actions_report.py:80),
    /// `@api.ondelete(at_uninstall=False)`: the accounting PDF generation
    /// engine needs its master reports.
    async fn unlink_except_master_tags(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let master_xmlids = MASTER_REPORT_XMLIDS;
        for master_xmlid in master_xmlids {
            // `self.env.ref(f"account.{master_xmlid}", raise_if_not_found=False)`
            let master_report = recs.env().ref_(&format!("account.{master_xmlid}"), false).await?;
            let Some(master_report) = master_report else { continue };
            // `if master_report and master_report in self:`
            let master_id = master_report.ids().first().cloned();
            if let Some(master_id) = master_id {
                if recs.ids().contains(&master_id) {
                    let name = master_report.get("name").await?.to_string();
                    return Err(OdooError::user(format!(
                        "You cannot delete this report ({name}), it is used by the accounting PDF generation engine."
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_rendering_context(self, report, docids, data)`
    /// (ir_actions_report.py:95): add `proforma` when asked through the
    /// context.
    async fn get_rendering_context(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _report: Value = p.get("report", Value::Null)?;
        let _docids: Value = p.get("docids", Value::Null)?;
        let _data: Value = p.get("data", Value::Null)?;
        p.done()?;
        // `data = super()._get_rendering_context(report, docids, data)`
        let mut data = cx
            .call_super(recs, args, kwargs)
            .await
            .and_then(|ret| ret_value_of(ret, "_get_rendering_context"))?;
        // `if self.env.context.get('proforma_invoice'): data['proforma'] = True`
        if recs.env().context().get("proforma_invoice").is_some_and(Value::is_truthy) {
            data.insert("proforma".to_string(), v!(true));
        }
        Ok(Ret::Value(Value::Object(data)))
    }
}

/// The `Value` a call returned, when it must carry one.
fn ret_value_of(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrActionsReport)]
}

/// The xml ids guarded by `_unlink_except_master_tags` (kept as data for the
/// tests and the integrators).
pub(crate) const MASTER_REPORT_XMLIDS: [&str; 7] = [
    "account_invoices",
    "action_account_original_vendor_bill",
    "account_invoices_without_payment",
    "action_report_journal",
    "action_report_payment_receipt",
    "action_report_account_statement",
    "action_report_account_hash_integrity",
];

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    #[test]
    fn test_meta_fields_and_methods_match_the_python_extension() {
        let def = IrActionsReport;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.actions.report".to_string()]);
        // is_invoice_report = fields.Boolean(string="Invoice report", copy=True)
        let fields = def.fields();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "is_invoice_report");
        assert_eq!(fields[0].string.as_deref(), Some("Invoice report"));
        assert_eq!(fields[0].copy, Some(true));

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_render_qweb_pdf_prepare_streams",
                "_is_invoice_report",
                "_get_splitted_report",
                "_pre_render_qweb_pdf",
                "_unlink_except_master_tags",
                "_get_rendering_context",
            ]
        );
        // @api.ondelete(at_uninstall=False)
        let ondelete = methods
            .iter()
            .find(|m| m.name == "_unlink_except_master_tags")
            .map(|m| m.flags.ondelete.map(|flag| flag.at_uninstall))
            .flatten();
        assert_eq!(ondelete, Some(false));
        // the guarded xml ids are the ones of the Python list
        assert_eq!(MASTER_REPORT_XMLIDS.len(), 7);
        assert_eq!(MASTER_REPORT_XMLIDS[0], "account_invoices");
        assert_eq!(MASTER_REPORT_XMLIDS[6], "action_report_account_hash_integrity");
    }

    #[test]
    fn test_collected_streams_round_trip_through_the_call_shape() {
        // the (key, entry) pairs the method results cross the dynamic calls as
        let streams = vec![
            (
                Value::Int(4),
                CollectedStream {
                    stream: Some(b"%PDF-1.4".to_vec()),
                    attachment: Some(7),
                },
            ),
            (
                Value::Bool(false),
                CollectedStream {
                    stream: None,
                    attachment: None,
                },
            ),
        ];
        let value = collected_streams_value(&streams);
        let parsed = collected_streams_from_value(&value).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0, v!(4));
        assert_eq!(parsed[0].1.stream.as_deref(), Some(b"%PDF-1.4".as_slice()));
        assert_eq!(parsed[0].1.attachment, Some(7));
        assert_eq!(parsed[1].0, v!(false));
        assert!(parsed[1].1.stream.is_none());
        assert_eq!(parsed[1].1.attachment, None);
    }

    #[tokio::test]
    async fn test_get_splitted_report_pdf_splits_by_res_id() {
        // `pdf_dict = {res_id: stream['stream'].getvalue() for ...}` — the
        // pairs value of `_pre_render_qweb_pdf` split into a dict by id
        let content = collected_streams_value(&[
            (
                Value::Int(1),
                CollectedStream {
                    stream: Some(b"pdf-one".to_vec()),
                    attachment: None,
                },
            ),
            (
                Value::Int(2),
                CollectedStream {
                    stream: Some(b"pdf-two".to_vec()),
                    attachment: Some(9),
                },
            ),
        ]);
        // a registry with `ir.actions.report` carrying only the override
        let mut registry = Registry::init("test_db_report_split", Vec::new());
        let mut class = ModelClass::new("ir.actions.report", ModelMeta::new("ir.actions.report"));
        let chains: HashMap<String, Vec<Method>> = HashMap::from([(
            "_get_splitted_report".to_string(),
            vec![Method::new("_get_splitted_report", get_splitted_report)],
        )]);
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("ir.actions.report", Arc::new(class));
        let env = Environment::null_cursor(Arc::new(registry));
        let recs = env.model("ir.actions.report");
        let ret = recs
            .call(
                "_get_splitted_report",
                &[v!("account.account_invoices"), content, v!("pdf")],
                &Object::new(),
            )
            .await
            .unwrap();
        let Value::Object(pdf_dict) = call_value(ret, "_get_splitted_report").unwrap() else {
            panic!("expected a dict");
        };
        assert_eq!(pdf_dict.len(), 2);
        assert_eq!(pdf_dict.get("1"), Some(&Value::binary(b"pdf-one".to_vec())));
        assert_eq!(pdf_dict.get("2"), Some(&Value::binary(b"pdf-two".to_vec())));
    }

    #[test]
    fn test_attachment_pdf_adapter_serves_the_record_data() {
        let attachment = AttachmentPdf {
            raw: Some(b"%PDF-1.4".to_vec()),
            mimetype: "application/pdf".to_string(),
            name: "bill.pdf".to_string(),
        };
        assert_eq!(PdfAttachment::raw(&attachment), Some(b"%PDF-1.4".as_slice()));
        assert_eq!(PdfAttachment::mimetype(&attachment), "application/pdf");
        assert_eq!(PdfAttachment::name(&attachment), "bill.pdf");
        // `pdf.to_pdf_stream(attachment)` returns the raw bytes for a pdf
        assert_eq!(odoo_pdf::to_pdf_stream(&attachment), Some(b"%PDF-1.4".to_vec()));
        // an empty raw gives None (Python warns and returns None)
        let empty = AttachmentPdf { raw: None, ..attachment };
        assert_eq!(odoo_pdf::to_pdf_stream(&empty), None);
    }
}
