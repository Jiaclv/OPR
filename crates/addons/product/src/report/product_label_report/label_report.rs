//! Port of `odoo/addons/product/report/product_label_report.py` (unit
//! product-rep-product_label_report): the abstract models behind the product
//! label reports — `ReportLabelBase` (the label preparation and pagination)
//! and the pdf / dymo / zpl `_get_report_values` entry points.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use super::shared::ret_value;

/// The `ZPL_TRANSLATE` module constant (product_label_report.py:6): the
/// encoding of the ZPL control and QWeb-sensitive characters as the
/// `_{:02X}` sequences the `^FH` field escape decodes.
fn zpl_translate(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '_' | '^' | '~' | '<' | '>' | '&' | '"' | '\'' => {
                out.push_str(&format!("_{:02X}", character as u32));
            }
            _ => out.push(character),
        }
    }
    out
}

/// The `_label_defaults` class attribute (product_label_report.py:13): the
/// keys every rendering label carries, whatever the caller provided.
fn label_defaults() -> Object {
    vals! {
        "barcode_type": "barcode",
        "barcode_value": "",
        "barcode_text": "",
        "copies": 1,
        "extra_content": "",
        "name": "",
        "primary_value": "",
        "reference": "",
        "secondary_text": "",
        "secondary_value": "",
        "secondary_value_suffix": "",
    }
}

/// `class ReportLabelBase(models.AbstractModel)` (product_label_report.py:9).
pub struct ReportLabelBase;

impl ModelDef for ReportLabelBase {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("report.product.label.base")        // _name
            .description("Base Label Report")                // _description
            .abstract_()                                     // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_prepare_invisible_label", _prepare_invisible_label),
            Method::new("_prepare_rendering_labels", _prepare_rendering_labels),
            Method::new("_expand_labels", _expand_labels),
            Method::new("_prepare_report_values", _prepare_report_values),
            Method::new("_organize_labels", _organize_labels),
            Method::new("_get_report_label_values", _get_report_label_values),
        ]
    }
}

method! {
    /// `_prepare_invisible_label(self)` (product_label_report.py:27): the
    /// placeholder filling the empty slots of a page.
    async fn _prepare_invisible_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return {'invisible': True}`
        Ok(Ret::Value(v!({"invisible": true})))
    }
}

method! {
    /// `_prepare_rendering_labels(self, labels)` (product_label_report.py:30):
    /// merge the defaults into each label, mark them visible and sanitize the
    /// extra html content.
    async fn _prepare_rendering_labels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let labels: Value = p.get("labels", Value::Null)?;
        p.done()?;
        let defaults = label_defaults();
        let mut rendering_labels: Vec<Value> = Vec::new();
        for label in labels.as_slice().expect("the labels list") {
            // Python: `rendering_label = {**self._label_defaults, **label, 'invisible': False}`
            let label_dict = label.as_object().cloned().unwrap_or_default();
            let mut rendering_label = defaults.clone();
            for (key, value) in &label_dict {
                rendering_label.insert(key.clone(), value.clone());
            }
            rendering_label.insert("invisible".to_string(), v!(false));
            // Python: `rendering_label['extra_content'] =
            //          html_sanitize(label.get('extra_content') or '')`
            let extra_content = label_dict
                .get("extra_content")
                .filter(|value| value.is_truthy())
                .and_then(Value::as_str)
                .unwrap_or("");
            let sanitized = odoo_tools::mail::html_sanitize(
                Some(extra_content),
                true,  // silent
                true,  // sanitize_tags
                false, // sanitize_attributes
                false, // sanitize_style
                true,  // sanitize_form
                true,  // sanitize_conditional_comments
                false, // strip_style
                false, // strip_classes
                "html",
            )?;
            rendering_label.insert("extra_content".to_string(), Value::from(sanitized.unwrap_or_default()));
            rendering_labels.push(Value::Object(rendering_label));
        }
        Ok(Ret::Value(Value::from_vec(rendering_labels)))
    }
}

method! {
    /// `_expand_labels(self, labels)` (product_label_report.py:42): one label
    /// dict per copy to print.
    async fn _expand_labels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let labels: Value = p.get("labels", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(expand_labels(&labels)))
    }
}

/// The body of `_expand_labels` (product_label_report.py:42): `[
/// dict(label) for label in labels for _copy in range(label['copies']) ]`.
fn expand_labels(labels: &Value) -> Value {
    let mut expanded: Vec<Value> = Vec::new();
    for label in labels.as_slice().expect("the labels list") {
        let copies = label.get("copies").and_then(Value::as_i64).unwrap_or(1).max(0) as usize;
        for _copy in 0..copies {
            expanded.push(label.clone());
        }
    }
    Value::from_vec(expanded)
}

method! {
    /// `_prepare_report_values(self, data)` (product_label_report.py:49): the
    /// expanded labels and the qweb template of the label.
    async fn _prepare_report_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data: Value = p.get("data", Value::Null)?;
        p.done()?;
        let data = data.as_object().cloned().unwrap_or_default();
        // Python: `'labels': self._expand_labels(self._prepare_rendering_labels(data['labels'])),
        //          'label_template': data['label_template']`
        let labels_value = Value::from_vec(vec![data.get("labels").cloned().unwrap_or(Value::Null)]);
        let rendering_labels = labels_value
            .as_slice()
            .and_then(<[Value]>::first)
            .cloned()
            .unwrap_or(Value::Bool(false));
        let expanded = expand_labels(&rendering_labels);
        let label_template = data.get("label_template").cloned().unwrap_or(Value::Null);
        Ok(Ret::Value(v!({
            "labels": expanded,
            "label_template": label_template,
        })))
    }
}

method! {
    /// `_organize_labels(self, labels, rows=1, columns=1)`
    /// (product_label_report.py:55): paginate the labels into pages of
    /// `rows * columns` slots (rows of `columns` labels), the empty slots
    /// filled with invisible labels.
    async fn _organize_labels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let labels: Value = p.get("labels", Value::Null)?;
        let rows: i64 = p.get("rows", 1)?;
        let columns: i64 = p.get("columns", 1)?;
        p.done()?;
        Ok(Ret::Value(organize_labels(&labels, rows.max(1) as usize, columns.max(1) as usize)))
    }
}

/// The body of `_organize_labels` (product_label_report.py:55).
fn organize_labels(labels: &Value, rows: usize, columns: usize) -> Value {
    let slots_per_page = rows * columns;
    let Some(labels_list) = labels.as_slice() else {
        // Python: `if not labels: return []` — a falsy labels value
        return v!([]);
    };
    if labels_list.is_empty() {
        return v!([]);
    }
    // the invisible placeholder fills the empty slots of the last page
    let invisible = v!({"invisible": true});
    let mut organized_pages: Vec<Value> = Vec::new();
    let mut page_start = 0;
    while page_start < labels_list.len() {
        // Python: `page_labels = list(labels[page_start:page_start + slots_per_page])`
        let end = (page_start + slots_per_page).min(labels_list.len());
        let mut page_labels: Vec<Value> = labels_list[page_start..end].to_vec();
        while page_labels.len() < slots_per_page {
            page_labels.push(invisible.clone());
        }
        // Python: `organized_pages.append([page_labels[row_start:row_start + columns]
        //          for row_start in range(0, slots_per_page, columns)])`
        let mut page_rows: Vec<Value> = Vec::new();
        for row_start in (0..slots_per_page).step_by(columns) {
            page_rows.push(Value::from_vec(page_labels[row_start..row_start + columns].to_vec()));
        }
        organized_pages.push(Value::from_vec(page_rows));
        page_start += slots_per_page;
    }
    Value::from_vec(organized_pages)
}

method! {
    /// `_get_report_label_values(self, labels, rows, columns)`
    /// (product_label_report.py:71): the paginated labels and their count.
    async fn _get_report_label_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let labels: Value = p.get("labels", Value::Null)?;
        let rows: i64 = p.get("rows", 1)?;
        let columns: i64 = p.get("columns", 1)?;
        p.done()?;
        // Python: `label_pages = self._organize_labels(labels, rows=rows, columns=columns)
        //          return {'label_pages': label_pages, 'page_numbers': len(label_pages)}`
        let label_pages = organize_labels(&labels, rows.max(1) as usize, columns.max(1) as usize);
        let page_numbers = label_pages.as_slice().map(<[Value]>::len).unwrap_or(0);
        Ok(Ret::Value(v!({
            "label_pages": label_pages,
            "page_numbers": v!(page_numbers),
        })))
    }
}

// ---------------------------------------------------------------------------
// The three concrete reports, `_inherit = 'report.product.label.base'`
// ---------------------------------------------------------------------------

/// `class ReportLabelPdf(models.AbstractModel)` (product_label_report.py:79).
pub struct ReportLabelPdf;

impl ModelDef for ReportLabelPdf {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // `_inherit = 'report.product.label.base'`
            inherit: vec!["report.product.label.base".into()],
            ..ModelMeta::new("report.product.report_product_label_pdf")
                .description("Label PDF Report")     // _description
                .abstract_()                          // models.AbstractModel
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_report_values", _get_report_values_pdf)]
    }
}

method! {
    /// `_get_report_values(self, docids, data)` (product_label_report.py:84):
    /// the paginated values of the pdf label report.
    async fn _get_report_values_pdf(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let docids: Vec<i64> = p.get("docids", Vec::new())?;
        let data: Value = p.get("data", Value::Null)?;
        p.done()?;
        let _ = docids;
        let data = data.as_object().cloned().unwrap_or_default();
        // Python: `layout = data['layout']`
        let layout = data.get("layout").cloned().unwrap_or(Value::Null);
        let layout = layout.as_object().cloned().unwrap_or_default();
        // Python: `report_values = self._prepare_report_values(data)`
        let report_values = report_values_of(recs, &data).await?;
        let mut report_values = report_values.as_object().cloned().unwrap_or_default();
        // Python: `labels = report_values.pop('labels')`
        let labels = report_values.shift_remove("labels").unwrap_or(Value::Null);
        // Python: `report_values.update(self._get_report_label_values(labels,
        //          layout['rows'], layout['columns']))`
        let rows = layout.get("rows").cloned().unwrap_or(v!(1));
        let columns = layout.get("columns").cloned().unwrap_or(v!(1));
        let label_values = ret_value(
            recs
                .call("_get_report_label_values", &[labels, rows, columns], &Object::new())
                .await?,
            "_get_report_label_values",
        )?;
        if let Some(label_values) = label_values.as_object() {
            for (key, value) in label_values {
                report_values.insert(key.clone(), value.clone());
            }
        }
        Ok(Ret::Value(Value::Object(report_values)))
    }
}

/// The body of `_prepare_report_values` (product_label_report.py:49), shared
/// by the three concrete reports through `self._prepare_report_values(data)`
/// (the method chain).
async fn report_values_of(recs: &Records, data: &Object) -> OdooResult<Value> {
    let data_value = Value::Object(data.clone());
    ret_value(
        recs.call("_prepare_report_values", &[data_value], &Object::new()).await?,
        "_prepare_report_values",
    )
}

/// `class ReportLabelDymo(models.AbstractModel)` (product_label_report.py:92).
pub struct ReportLabelDymo;

impl ModelDef for ReportLabelDymo {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // `_inherit = 'report.product.label.base'`
            inherit: vec!["report.product.label.base".into()],
            ..ModelMeta::new("report.product.report_product_label_dymo")
                .description("Label Dymo Report")    // _description
                .abstract_()                          // models.AbstractModel
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_report_values", _get_report_values_dymo)]
    }
}

method! {
    /// `_get_report_values(self, docids, data)` (product_label_report.py:97):
    /// one page per label for the dymo report.
    async fn _get_report_values_dymo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let docids: Vec<i64> = p.get("docids", Vec::new())?;
        let data: Value = p.get("data", Value::Null)?;
        p.done()?;
        let _ = docids;
        let data = data.as_object().cloned().unwrap_or_default();
        let report_values = report_values_of(recs, &data).await?;
        let mut report_values = report_values.as_object().cloned().unwrap_or_default();
        // Python: `report_values['page_numbers'] = len(report_values['labels'])`
        let page_numbers = report_values
            .get("labels")
            .and_then(Value::as_slice)
            .map(<[Value]>::len)
            .unwrap_or(0);
        report_values.insert("page_numbers".to_string(), Value::Int(page_numbers as i64));
        Ok(Ret::Value(Value::Object(report_values)))
    }
}

/// `class ReportLabelZpl(models.AbstractModel)` (product_label_report.py:103).
pub struct ReportLabelZpl;

impl ModelDef for ReportLabelZpl {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // `_inherit = 'report.product.label.base'`
            inherit: vec!["report.product.label.base".into()],
            ..ModelMeta::new("report.product.report_product_label_zpl")
                .description("Label ZPL Report")     // _description
                .abstract_()                          // models.AbstractModel
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_report_values", _get_report_values_zpl)]
    }
}

method! {
    /// `_get_report_values(self, docids, data)` (product_label_report.py:108):
    /// the label values with the ZPL control and QWeb-sensitive characters
    /// encoded.
    async fn _get_report_values_zpl(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let docids: Vec<i64> = p.get("docids", Vec::new())?;
        let data: Value = p.get("data", Value::Null)?;
        p.done()?;
        let _ = docids;
        let data = data.as_object().cloned().unwrap_or_default();
        let report_values = report_values_of(recs, &data).await?;
        let mut report_values = report_values.as_object().cloned().unwrap_or_default();
        // Python: `for label in report_values['labels']:
        //          for key, value in label.items():
        //              if key != 'barcode_type' and isinstance(value, str):
        //                  label[key] = value.translate(ZPL_TRANSLATE)`
        if let Some(labels) = report_values.get_mut("labels").and_then(Value::as_array_mut) {
            for label in labels.iter_mut() {
                let Some(label) = label.as_object_mut() else { continue };
                for (key, value) in label.iter_mut() {
                    if key != "barcode_type" {
                        if let Value::Str(text) = value {
                            *value = Value::from(zpl_translate(text));
                        }
                    }
                }
            }
        }
        Ok(Ret::Value(Value::Object(report_values)))
    }
}
