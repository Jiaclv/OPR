//! Port of `odoo/addons/web/controllers/export.py` (unit web-ctl-binary).
//!
//! The grouped-export machinery ([`GroupsTreeNode`], [`ExportRows`], the xlsx
//! writers) and the export controllers (`Export`, `ExportFormat`,
//! `CSVExport`, `ExcelExport`). The Python inheritance
//! `CSVExport(ExportFormat, Controller)` becomes the [`ExportFormat`] enum +
//! route handlers (docs/HTTP_DESIGN.md Â§3).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::model_class::ModelClass;
use odoo_orm::records::Records;
use odoo_http::requestlib::{json_dumps, Request};
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Handler, Readonly, Route, RouteArgs, RouteType};
use odoo_http::stream::content_disposition;
use odoo_tools::binary::{BinaryBytes, BinaryValue};
use odoo_tools::constants::IN_MAX;
use odoo_tools::misc::iter::split_every;
use odoo_tools::osutil::clean_filename_default;

/// The xlsx row/cell bounds (`worksheet.xls_rowmax` / `xls_colmax` /
/// `xls_strmax`), defined in `binary.rs`.
use super::{XLS_COLMAX, XLS_ROWMAX, XLS_STRMAX};

/// Python `_logger` (`logging.getLogger(__name__)`).
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new(LOGGER)
}

/// The Python logger name (`__name__`).
const LOGGER: &str = "odoo.addons.web.controllers.export";

/// The recordset carried by a model-call result.
fn ret_records(ret: Ret) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        Ret::Value(value) => Err(OdooError::internal(format!(
            "expected a recordset from the model call, got {} ({value})",
            value.type_name()
        ))),
        Ret::None => Err(OdooError::internal(
            "expected a recordset from the model call, got None",
        )),
    }
}

/// The value carried by a model-call result.
fn ret_value(ret: Ret) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::Records(records) => Err(OdooError::internal(format!(
            "expected a value from the model call, got a recordset of {}",
            records.model_name()
        ))),
        Ret::None => Err(OdooError::internal(
            "expected a value from the model call, got None",
        )),
    }
}

/// The parameters of one handler call (see `binary.rs::merged_params`).
fn merged_params(args: &RouteArgs) -> Object {
    let mut params = args.kwargs.clone();
    for (key, value) in &args.path {
        params.insert(key.clone(), value.clone());
    }
    params
}

/// A `type='jsonrpc'` route result serialized as a `Response` (see
/// `binary.rs::jsonrpc_result`).
async fn jsonrpc_result(_req: &Request, result: &Value) -> OdooResult<Response> {
    let data = json_dumps(result);
    let mut response = Response::new(data);
    let length = response.data().map(|data| data.len()).unwrap_or(0);
    response.headers_mut().insert(
        "content-length",
        length
            .to_string()
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid Content-Length: {e}")))?,
    );
    response.headers_mut().insert(
        "content-type",
        "application/json; charset=utf-8"
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid Content-Type: {e}")))?,
    );
    Ok(response)
}

/// Wrap one async handler into the boxed [`Handler`] shape of the routing map.
macro_rules! http_handler {
    ($name:ident) => {{
        let handler: Handler =
            Arc::new(|req: &Request, args: RouteArgs| Box::pin(async move { $name(req, args).await }));
        handler
    }};
}

// ---------------------------------------------------------------------------
// none_values_filtered / allow_empty_iterable / OPERATOR_MAPPING
// ---------------------------------------------------------------------------

/// An aggregate over the values of one field: the argument holds `None` for
/// the missing entries of `aggregated_values`, and the result is `None` when
/// the Python aggregate returns nothing (`allow_empty_iterable`).
type AggregateFn = fn(&[Option<Value>]) -> OdooResult<Option<Value>>;

/// `max`, wrapped by `none_values_filtered(allow_empty_iterable(...))`: the
/// maximum of the values that are not `None`, `None` when nothing is left.
fn aggregate_max(data: &[Option<Value>]) -> OdooResult<Option<Value>> {
    let mut best: Option<Value> = None;
    for value in data.iter().flatten() {
        if value.is_null() {
            // none_values_filtered
            continue;
        }
        match best.as_ref() {
            None => best = Some(value.clone()),
            Some(best_value) => match value.py_cmp(best_value) {
                Some(Ordering::Greater) => best = Some(value.clone()),
                Some(_) => {}
                None => {
                    return Err(OdooError::internal(format!(
                        "'>' not supported between instances of '{}' and '{}'",
                        value.type_name(),
                        best_value.type_name()
                    )))
                }
            },
        }
    }
    Ok(best)
}

/// `min`, wrapped like `max`.
fn aggregate_min(data: &[Option<Value>]) -> OdooResult<Option<Value>> {
    let mut best: Option<Value> = None;
    for value in data.iter().flatten() {
        if value.is_null() {
            // none_values_filtered
            continue;
        }
        match best.as_ref() {
            None => best = Some(value.clone()),
            Some(best_value) => match value.py_cmp(best_value) {
                Some(Ordering::Less) => best = Some(value.clone()),
                Some(_) => {}
                None => {
                    return Err(OdooError::internal(format!(
                        "'<' not supported between instances of '{}' and '{}'",
                        value.type_name(),
                        best_value.type_name()
                    )))
                }
            },
        }
    }
    Ok(best)
}

/// `sum`: `0` plus each value. `None` is not a number and raises, like the
/// Python `sum` over a `None`.
fn aggregate_sum(data: &[Option<Value>]) -> OdooResult<Option<Value>> {
    let mut total = 0f64;
    let mut is_float = false;
    for value in data.iter() {
        let Some(value) = value else {
            return Err(OdooError::internal(
                "TypeError: unsupported operand type(s) for +: 'int' and 'NoneType'",
            ));
        };
        if !value.is_number() {
            return Err(OdooError::internal(format!(
                "TypeError: unsupported operand type(s) for +: 'int' and '{}'",
                value.type_name()
            )));
        }
        total += value.to_f64().unwrap_or(0.0);
        is_float |= matches!(value, Value::Float(_));
    }
    Ok(Some(if is_float { Value::Float(total) } else { Value::Int(total as i64) }))
}

/// `bool_and`: `all()` â€” `None` is falsy, an empty iterable is `True`.
fn aggregate_all(data: &[Option<Value>]) -> OdooResult<Option<Value>> {
    Ok(Some(Value::Bool(
        data.iter().all(|value| value.as_ref().map(Value::is_truthy).unwrap_or(false)),
    )))
}

/// `bool_or`: `any()` â€” `None` is falsy, an empty iterable is `False`.
fn aggregate_any(data: &[Option<Value>]) -> OdooResult<Option<Value>> {
    Ok(Some(Value::Bool(
        data.iter().any(|value| value.as_ref().map(Value::is_truthy).unwrap_or(false)),
    )))
}

/// `OPERATOR_MAPPING`.
fn operator_mapping(aggregator: &str) -> Option<AggregateFn> {
    match aggregator {
        "max" => Some(aggregate_max),
        "min" => Some(aggregate_min),
        "sum" => Some(aggregate_sum),
        "bool_and" => Some(aggregate_all),
        "bool_or" => Some(aggregate_any),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// GroupsTreeNode
// ---------------------------------------------------------------------------

/// This class builds an ordered tree of groups from the result of a
/// `formatted_read_group`. The `formatted_read_group` returns a list of
/// dictionnaries and each dictionnary is used to build a leaf. The entire
/// tree is built by inserting all leaves.
pub struct GroupsTreeNode {
    /// `_model`: the model being exported (the composed class carries `_name`
    /// and `_fields`).
    model: Arc<ModelClass>,
    /// `_export_field_names`: exported field names (e.g. 'journal_id',
    /// 'account_id/name', ...).
    export_field_names: Vec<String>,
    /// `_groupby`.
    groupby: Vec<String>,
    /// `_groupby_type`.
    groupby_type: Vec<String>,
    /// `count`: total number of records in the subtree.
    count: i64,
    /// `children`: an `OrderedDict` keyed by the groupby value â€” a vector of
    /// `(key, node)` preserving the insertion order, compared with Python `==`.
    children: Vec<(Value, GroupsTreeNode)>,
    /// `data`: only leaf nodes have data (the exported rows of the group).
    data: Vec<Vec<Value>>,
    /// `aggregated_values` (`functools.cached_property`): memoized once (a
    /// `Mutex`: the tree is shared with the writer through `&self`).
    aggregated_values_cache: Mutex<Option<Object>>,
}

impl GroupsTreeNode {
    /// `__init__(model, fields, groupby, groupby_type)`.
    pub fn new(
        model: Arc<ModelClass>,
        export_field_names: Vec<String>,
        groupby: Vec<String>,
        groupby_type: Vec<String>,
    ) -> GroupsTreeNode {
        GroupsTreeNode {
            model,
            export_field_names,
            groupby,
            groupby_type,
            count: 0,
            children: Vec::new(),
            data: Vec::new(),
            aggregated_values_cache: Mutex::new(None),
        }
    }

    /// `self.count`.
    pub fn count(&self) -> i64 {
        self.count
    }

    /// `self.children`.
    pub fn children(&self) -> &[(Value, GroupsTreeNode)] {
        &self.children
    }

    /// `self.data`.
    pub fn data(&self) -> &[Vec<Value>] {
        &self.data
    }

    /// `self._groupby_type`.
    pub fn groupby_type(&self) -> &[String] {
        &self.groupby_type
    }

    /// `_get_aggregate(field_name, data, aggregator)`.
    fn get_aggregate(
        &self,
        field_name: &str,
        data: Vec<Option<Value>>,
        aggregator: &str,
    ) -> OdooResult<Option<Value>> {
        // When exporting one2many fields, multiple data lines might be
        // exported for one record. Blank cells of additionnal lines are filled
        // with an empty string. This could lead to '' being aggregated with an
        // integer or float.
        let data: Vec<Option<Value>> = data
            .into_iter()
            .filter(|value| !value.as_ref().map(|v| v.py_eq(&Value::from(""))).unwrap_or(false))
            .collect();

        if aggregator == "avg" {
            return self.get_avg_aggregate(field_name, &data);
        }

        let Some(aggregate_func) = operator_mapping(aggregator) else {
            _logger().warning(format!(
                "Unsupported export of aggregator '{}' for field {} on model {}",
                aggregator,
                field_name,
                self.model.name
            ));
            return Ok(None);
        };

        if !self.data.is_empty() {
            return aggregate_func(&data);
        }
        let child_values: Vec<Option<Value>> = self
            .children
            .iter()
            .map(|(_, child)| Ok(child.aggregated_values()?.get(field_name).cloned()))
            .collect::<OdooResult<Vec<_>>>()?;
        aggregate_func(&child_values)
    }

    /// `_get_avg_aggregate(field_name, data)`.
    fn get_avg_aggregate(&self, field_name: &str, data: &[Option<Value>]) -> OdooResult<Option<Value>> {
        let aggregate_func = operator_mapping("sum").expect("OPERATOR_MAPPING['sum']");
        if self.count == 0 {
            return Ok(None);
        }
        if !self.data.is_empty() {
            let sum = aggregate_func(data)?;
            return Ok(Some(Value::Float(
                sum.as_ref().and_then(Value::to_f64).unwrap_or(0.0) / self.count as f64,
            )));
        }
        // `child.aggregated_values.get(field_name) * child.count` â€” a `None`
        // or a non-number raises `TypeError`, like the Python multiplication.
        let mut children_sums = Vec::with_capacity(self.children.len());
        for (_, child) in &self.children {
            let value = child.aggregated_values()?.get(field_name).cloned();
            match value {
                Some(value) if value.is_number() => {
                    children_sums
                        .push(Some(Value::Float(value.to_f64().unwrap_or(0.0) * child.count as f64)));
                }
                other => {
                    return Err(OdooError::internal(format!(
                        "TypeError: unsupported operand type(s) for *: '{}' and 'int'",
                        other.map(|v| v.type_name()).unwrap_or("NoneType")
                    )))
                }
            }
        }
        let sum = aggregate_func(&children_sums)?;
        Ok(Some(Value::Float(
            sum.as_ref().and_then(Value::to_f64).unwrap_or(0.0) / self.count as f64,
        )))
    }

    /// `_get_aggregated_field_names()`: return field names of exported field
    /// having a group operator.
    fn get_aggregated_field_names(&self) -> Vec<&str> {
        let mut aggregated_field_names = Vec::new();
        for export_field_name in &self.export_field_names {
            let field_name = if export_field_name == ".id" { "id" } else { export_field_name.as_str() };
            if field_name.contains('/') || !self.model.fields.contains_key(field_name) {
                // Currently no support of aggregated value for nested record fields
                // e.g. line_ids/analytic_line_ids/amount
                continue;
            }
            let field = &self.model.fields[field_name];
            if field.aggregator.is_some() {
                aggregated_field_names.push(field_name);
            }
        }
        aggregated_field_names
    }

    /// `aggregated_values` (a lazy property memoizing the aggregated values of
    /// children nodes to avoid useless recomputations).
    pub fn aggregated_values(&self) -> OdooResult<Object> {
        if let Some(cached) = self
            .aggregated_values_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
        {
            return Ok(cached.clone());
        }

        let mut aggregated_values = Object::new();
        let aggregated_field_names = self.get_aggregated_field_names();

        // Transpose the data matrix to group all values of each field in one
        // iterable (`zip(*self.data)`: the columns stop at the shortest row).
        let width = self.data.iter().map(Vec::len).min().unwrap_or(0);
        for (index, export_field_name) in self.export_field_names.iter().enumerate() {
            // Python: `field_data = (self.data and next(field_values)) or []` â€”
            // an empty `data` has no columns at all; running out of columns is
            // a `StopIteration` the Python does not catch.
            let field_data: Vec<Option<Value>> = if self.data.is_empty() {
                Vec::new()
            } else if index < width {
                self.data.iter().map(|row| Some(row[index].clone())).collect()
            } else {
                return Err(OdooError::internal(
                    "StopIteration: no more columns in the exported rows",
                ));
            };

            if aggregated_field_names.contains(&export_field_name.as_str()) {
                let field = &self.model.fields[export_field_name.as_str()];
                let aggregate = self.get_aggregate(
                    export_field_name,
                    field_data,
                    field.aggregator.as_deref().unwrap_or_default(),
                )?;
                aggregated_values.insert(export_field_name.clone(), aggregate.unwrap_or(null));
            }
        }

        *self
            .aggregated_values_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(aggregated_values.clone());
        Ok(aggregated_values)
    }

    /// `child(key)`: return the child identified by `key`.
    ///
    /// If it doesn't exists inserts a default node and returns it.
    ///
    /// - `key`: child key identifier (groupby value as returned by
    ///   formatted_read_group, usually (id, display_name))
    ///
    /// Returns the child node.
    pub fn child(&mut self, key: Value) -> &mut GroupsTreeNode {
        if let Some(index) = self.children.iter().position(|(child_key, _)| child_key.py_eq(&key)) {
            return &mut self.children[index].1;
        }
        self.children.push((
            key.clone(),
            GroupsTreeNode::new(
                self.model.clone(),
                self.export_field_names.clone(),
                self.groupby.clone(),
                self.groupby_type.clone(),
            ),
        ));
        &mut self.children.last_mut().expect("just pushed").1
    }

    /// `insert_leaf(group, data)`: build a leaf from `group` and insert it in
    /// the tree.
    ///
    /// - `group`: dict as returned by `formatted_read_group`
    pub fn insert_leaf(&mut self, group: &Object, data: Vec<Vec<Value>>) -> OdooResult<()> {
        // Python: `leaf_path = [group.get(groupby_field) for groupby_field in
        // self._groupby]`
        let leaf_path: Vec<Value> = self
            .groupby
            .iter()
            .map(|groupby_field| group.get(groupby_field).cloned().unwrap_or(null))
            .collect();
        // Python: `count = group.pop('__count')` â€” the caller does not reuse
        // the dict afterwards, so the value is only read here.
        let count = group
            .get("__count")
            .and_then(Value::to_i64)
            .ok_or_else(|| OdooError::internal("KeyError: '__count'"))?;

        // Follow the path from the top level group to the deepest group which
        // actually contains the records' data.
        let mut node = self; // root
        node.count += count;
        for node_key in leaf_path {
            // Go down to the next node or create one if it does not exist yet.
            node = node.child(node_key);
            // Update count value and aggregated value.
            node.count += count;
        }

        node.data = data;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// ExportRows
// ---------------------------------------------------------------------------

/// Rows of the export of ``records``, generated by batches of records so that
/// they are not all kept in memory.
pub struct ExportRows {
    pub records: Records,
    pub field_names: Vec<String>,
}

impl ExportRows {
    /// `__init__(records, field_names)`.
    pub fn new(records: Records, field_names: Vec<String>) -> ExportRows {
        ExportRows { records, field_names }
    }

    /// The batches of `__iter__` (`split_every(IN_MAX, self.records.ids, ...)`).
    pub fn batches(&self) -> Vec<Vec<Id>> {
        split_every(IN_MAX as usize, self.records.ids().to_vec())
    }

    /// The rows of one batch:
    ///
    /// ```python
    /// yield from batch.export_data(self.field_names).get('datas', [])
    /// batch.invalidate_recordset()
    /// ```
    pub async fn batch_rows(&self, batch: &[Id]) -> OdooResult<Vec<Vec<Value>>> {
        let records = self.records.browse(batch.to_vec());
        let value = ret_value(
            records
                .call(
                    "export_data",
                    &[Value::from_vec(self.field_names.iter().cloned())],
                    &Object::new(),
                )
                .await?,
        )?;
        let datas = value.get("datas").cloned().unwrap_or_else(|| Value::Array(Vec::new()));
        // `batch.invalidate_recordset()`
        records.call("invalidate_recordset", &[], &Object::new()).await?;
        match datas {
            Value::Array(rows) => rows
                .into_iter()
                .map(|row| match row {
                    Value::Array(cells) | Value::Tuple(cells) => Ok(cells),
                    other => Err(OdooError::internal(format!(
                        "export_data must return rows, got {}",
                        other.type_name()
                    ))),
                })
                .collect(),
            other => Err(OdooError::internal(format!(
                "export_data must return 'datas', got {}",
                other.type_name()
            ))),
        }
    }
}

// ---------------------------------------------------------------------------
// ExportXlsxWriter / GroupExportXlsxWriter
// ---------------------------------------------------------------------------

/// The style of a written cell (`workbook.add_format({...})` of the Python
/// constructor).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XlsxStyle {
    /// `base_style` (`{'text_wrap': True}`).
    Base,
    /// `header_style` (`{'bold': True}`).
    Header,
    /// `date_style` (`{'text_wrap': True, 'num_format': 'yyyy-mm-dd'}`).
    Date,
    /// `datetime_style` (`{'text_wrap': True, 'num_format': 'yyyy-mm-dd hh:mm:ss'}`).
    Datetime,
    /// `float_style` (`{'text_wrap': True, 'num_format': '#,##0.00'}`).
    Float,
    /// `monetary_style` (the `#,##0.00...` format of the currency decimal
    /// places).
    Monetary,
    /// `header_bold_style` (`{'text_wrap': True, 'bold': True, 'bg_color': '#e9ecef'}`).
    HeaderBold,
    /// `header_bold_style_float` (+ `num_format: '#,##0.00'`).
    HeaderBoldFloat,
    /// `header_bold_style_monetary` (+ the monetary number format).
    HeaderBoldMonetary,
}

/// One written cell: the converted value and its style (`worksheet.write`).
#[derive(Clone, Debug, PartialEq)]
pub struct XlsxCell {
    pub value: Value,
    pub style: XlsxStyle,
}

/// The structured content the writer produces instead of an xlsx file: the
/// written cells plus the column width (see `close()`).
#[derive(Debug, Default)]
pub struct XlsxContent {
    /// The worksheet grid, padded to the written bounds.
    pub cells: Vec<Vec<Option<XlsxCell>>>,
    /// `worksheet.set_column(0, max(0, len(self.columns_headers) - 1), 30)`.
    pub column_width: u64,
}

/// `rust_xlsxwriter::XlsxError` as an internal error (the Python workbook
/// methods raise `Exception` subclasses the port has no taxonomy for).
fn xlsx_error(error: rust_xlsxwriter::XlsxError) -> OdooError {
    OdooError::internal(format!("xlsx error: {error}"))
}

/// The `workbook.add_format({...})` calls of the Python `__init__`s: one
/// `rust_xlsxwriter::Format` per [`XlsxStyle`], built from the currency
/// decimal places (see `ExportXlsxWriter::decimal_places`).
struct XlsxFormats {
    base: rust_xlsxwriter::Format,
    header: rust_xlsxwriter::Format,
    date: rust_xlsxwriter::Format,
    datetime: rust_xlsxwriter::Format,
    float: rust_xlsxwriter::Format,
    monetary: rust_xlsxwriter::Format,
    header_bold: rust_xlsxwriter::Format,
    header_bold_float: rust_xlsxwriter::Format,
    header_bold_monetary: rust_xlsxwriter::Format,
}

impl XlsxFormats {
    /// The nine formats of the Python constructors.
    fn new(decimal_places: i64) -> XlsxFormats {
        let monetary_num_format = format!("#,##0.{}", "0".repeat(decimal_places.max(0) as usize));
        let base = rust_xlsxwriter::Format::new().set_text_wrap();
        let header = rust_xlsxwriter::Format::new().set_bold();
        let date = rust_xlsxwriter::Format::new().set_text_wrap().set_num_format("yyyy-mm-dd");
        let datetime = rust_xlsxwriter::Format::new()
            .set_text_wrap()
            .set_num_format("yyyy-mm-dd hh:mm:ss");
        let float = rust_xlsxwriter::Format::new().set_text_wrap().set_num_format("#,##0.00");
        let monetary = rust_xlsxwriter::Format::new().set_text_wrap().set_num_format(&monetary_num_format);
        let header_bold = rust_xlsxwriter::Format::new()
            .set_text_wrap()
            .set_bold()
            .set_background_color(rust_xlsxwriter::Color::RGB(0xE9ECEF));
        let header_bold_float = header_bold.clone().set_num_format("#,##0.00");
        let header_bold_monetary = header_bold.clone().set_num_format(&monetary_num_format);
        XlsxFormats {
            base,
            header,
            date,
            datetime,
            float,
            monetary,
            header_bold,
            header_bold_float,
            header_bold_monetary,
        }
    }

    /// The format of one written cell.
    fn format_of(&self, style: XlsxStyle, _monetary_num_format: &str) -> &rust_xlsxwriter::Format {
        match style {
            XlsxStyle::Base => &self.base,
            XlsxStyle::Header => &self.header,
            XlsxStyle::Date => &self.date,
            XlsxStyle::Datetime => &self.datetime,
            XlsxStyle::Float => &self.float,
            XlsxStyle::Monetary => &self.monetary,
            XlsxStyle::HeaderBold => &self.header_bold,
            XlsxStyle::HeaderBoldFloat => &self.header_bold_float,
            XlsxStyle::HeaderBoldMonetary => &self.header_bold_monetary,
        }
    }
}

/// `worksheet.write(row, column, cell_value, style)` for a converted value:
/// `write_string` / `write_number` / `write_boolean` / `write_datetime`
/// (chrono types through the `chrono` feature) / `write_blank` for `None`.
fn write_xlsx_cell(
    worksheet: &mut rust_xlsxwriter::Worksheet,
    row: rust_xlsxwriter::RowNum,
    column: rust_xlsxwriter::ColNum,
    value: &Value,
    format: &rust_xlsxwriter::Format,
) -> OdooResult<()> {
    let result = match value {
        Value::Null => worksheet.write_blank(row, column, format),
        Value::Bool(b) => worksheet.write_boolean_with_format(row, column, *b, format),
        Value::Int(i) => worksheet.write_number_with_format(row, column, *i as f64, format),
        Value::Float(f) => worksheet.write_number_with_format(row, column, *f, format),
        Value::Date(date) => worksheet.write_datetime_with_format(row, column, *date, format),
        Value::Datetime(dt) => worksheet.write_datetime_with_format(row, column, *dt, format),
        // strings (and anything `write_cell` already converted to one)
        other => worksheet.write_string_with_format(row, column, other.to_string(), format),
    };
    result.map_err(xlsx_error)?;
    Ok(())
}

/// `ExportXlsxWriter(fields, columns_headers)`.
///
/// `write` records the converted cells into [`XlsxContent`], and `close`
/// serializes that content into the xlsx zip container with
/// `rust_xlsxwriter` (the port of the Python `xlsxwriter` workbook; its
/// `constant_memory` mode is not available, the cells are written in memory).
pub struct ExportXlsxWriter {
    /// `self.fields`.
    pub fields: Vec<Object>,
    /// `self.columns_headers`.
    pub columns_headers: Vec<String>,
    /// `self.decimal_places`: the `res.currency` decimal places of the
    /// monetary number formats.
    pub decimal_places: i64,
    /// The worksheet (`self.worksheet`): the written cells and the column
    /// width.
    pub content: XlsxContent,
    /// `self.value`: set by `close()`.
    pub value: Option<Vec<u8>>,
}

impl ExportXlsxWriter {
    /// `__init__(fields, columns_headers)`.
    pub async fn new(
        req: &Request,
        fields: Vec<Object>,
        columns_headers: Vec<String>,
    ) -> OdooResult<ExportXlsxWriter> {
        // FIXME: Should depends of the currency field for each row (also maybe
        // add the currency symbol)
        // Python: `decimal_places = request.env['res.currency']
        //     ._read_group([], aggregates=['decimal_places:max'])[0][0]`
        let decimal_places = ret_value(
            req.env()?
                .model("res.currency")
                .call(
                    "_read_group",
                    &[Value::Array(Vec::new())],
                    &vals! {"aggregates": v!(["decimal_places:max"])},
                )
                .await?,
        )?
        .idx(0)
        .and_then(|group| group.idx(0))
        .and_then(Value::to_i64)
        .unwrap_or(2); // `(decimal_places or 2)`

        Ok(ExportXlsxWriter {
            fields,
            columns_headers,
            decimal_places,
            content: XlsxContent { cells: Vec::new(), column_width: 0 },
            value: None,
        })
    }

    /// The number format of the monetary styles
    /// (`f'#,##0.{(decimal_places or 2) * "0"}'`).
    pub fn monetary_num_format(&self) -> String {
        format!("#,##0.{}", "0".repeat(self.decimal_places.max(0) as usize))
    }

    /// `__enter__`: `self.write_header()`.
    pub fn write_header(&mut self) -> OdooResult<()> {
        // Write main header
        for i in 0..self.columns_headers.len() {
            let column_header = self.columns_headers[i].clone();
            self.write(0, i, Value::from(column_header.as_str()), XlsxStyle::Header)?;
        }
        // `worksheet.set_column(0, max(0, len(self.columns_headers) - 1), 30)`
        // — around 220 pixels
        self.content.column_width = 30;
        Ok(())
    }

    /// `close()`: serialize the workbook (`self.workbook.close()`).
    pub fn close(&mut self) -> OdooResult<()> {
        // Python: `self.workbook.close(); self.value = self.output.getvalue()`
        // — the workbook holds the nine formats of `__init__` and the cells
        // the `write` calls recorded in `self.content`; `rust_xlsxwriter`
        // serializes the zip container here.
        let mut workbook = rust_xlsxwriter::Workbook::new();
        let worksheet = workbook.add_worksheet();
        let formats = XlsxFormats::new(self.decimal_places);
        for (row_index, row) in self.content.cells.iter().enumerate() {
            for (column_index, cell) in row.iter().enumerate() {
                let Some(cell) = cell else { continue };
                let format = formats.format_of(cell.style, &self.monetary_num_format());
                write_xlsx_cell(worksheet, row_index as u32, column_index as u16, &cell.value, &format)?;
            }
        }
        // `worksheet.set_column(0, max(0, len(self.columns_headers) - 1), 30)`
        // (from `write_header`; the stored `column_width` is the width value)
        if self.content.column_width > 0 {
            for column in 0..self.columns_headers.len() {
                worksheet
                    .set_column_width(column as u16, self.content.column_width as f64)
                    .map_err(xlsx_error)?;
            }
        }
        self.value = Some(workbook.save_to_buffer().map_err(xlsx_error)?);
        Ok(())
    }

    /// `write(row, column, cell_value, style=None)`.
    pub fn write(&mut self, row: usize, column: usize, cell_value: Value, style: XlsxStyle) -> OdooResult<()> {
        // Python: `if self.worksheet.write(row, column, cell_value, style) == -1:`
        // â€” the only rejected cells are the ones outside the worksheet.
        if row >= XLS_ROWMAX {
            return Err(OdooError::user(format!(
                "There are too many rows ({count} rows, limit: {limit}) to export as Excel 2007-2013 (.xlsx) format. Consider splitting the export.",
                count = row,
                limit = XLS_ROWMAX - 1
            )));
        }
        if column >= XLS_COLMAX {
            return Err(OdooError::user(format!(
                "There are too many columns ({count} columns, limit: {limit}) to export as Excel 2007-2013 (.xlsx) format. Consider splitting the export.",
                count = self.columns_headers.len(),
                limit = XLS_COLMAX
            )));
        }
        if self.content.cells.len() <= row {
            self.content.cells.resize(row + 1, Vec::new());
        }
        let row_cells = &mut self.content.cells[row];
        if row_cells.len() <= column {
            row_cells.resize(column + 1, None);
        }
        row_cells[column] = Some(XlsxCell { value: cell_value, style });
        Ok(())
    }

    /// `write_cell(row, column, cell_value)`.
    pub fn write_cell(&mut self, row: usize, column: usize, cell_value: Value) -> OdooResult<()> {
        let mut cell_value = cell_value;

        if let Value::Binary(bytes) = &cell_value {
            // `isinstance(cell_value, BinaryValue)` / `isinstance(cell_value,
            // bytes)`: because xlsx uses raw export, we can get a bytes object
            // here. xlsxwriter does not support bytes values in Python 3 ->
            // encode to base64
            cell_value = Value::Str(BinaryBytes::new(bytes.clone(), "").to_base64());
        } else if matches!(cell_value, Value::Array(_) | Value::Tuple(_) | Value::Object(_)) {
            // `isinstance(cell_value, (list, tuple, dict))`
            cell_value = Value::Str(cell_value.to_string());
        }

        if let Value::Str(text) = &cell_value {
            if text.chars().count() > XLS_STRMAX {
                // Python: `cell_value = request.env._("The content of this cell
                // is too long for an XLSX file (more than %s characters).
                // Please use the CSV format for this export.", ...xls_strmax)`
                cell_value = Value::Str(format!(
                    "The content of this cell is too long for an XLSX file (more than {XLS_STRMAX} characters). Please use the CSV format for this export."
                ));
            } else {
                cell_value = Value::Str(text.replace('\r', " "));
            }
        }

        let cell_style = match &cell_value {
            Value::Datetime(_) => XlsxStyle::Datetime,
            Value::Date(_) => XlsxStyle::Date,
            Value::Float(_) => {
                let field_type = self
                    .fields
                    .get(column)
                    .and_then(|field| field.get("type"))
                    .and_then(Value::as_str);
                if field_type == Some("monetary") {
                    XlsxStyle::Monetary
                } else {
                    XlsxStyle::Float
                }
            }
            _ => XlsxStyle::Base,
        };
        self.write(row, column, cell_value, cell_style)
    }
}

/// `GroupExportXlsxWriter(ExportXlsxWriter)`: the writer of a grouped export.
pub struct GroupExportXlsxWriter {
    /// The inherited writer (`super()`).
    pub base: ExportXlsxWriter,
}

impl GroupExportXlsxWriter {
    /// `__init__(fields, columns_headers)`.
    pub async fn new(
        req: &Request,
        fields: Vec<Object>,
        columns_headers: Vec<String>,
    ) -> OdooResult<GroupExportXlsxWriter> {
        Ok(GroupExportXlsxWriter { base: ExportXlsxWriter::new(req, fields, columns_headers).await? })
    }

    /// `__enter__`: `self.write_header()` (inherited).
    pub fn write_header(&mut self) -> OdooResult<()> {
        self.base.write_header()
    }

    /// `write_group(row, column, group_name, group, group_depth=0)`.
    pub fn write_group(
        &mut self,
        row: usize,
        column: usize,
        group_name: &Value,
        group: &GroupsTreeNode,
        group_depth: usize,
    ) -> OdooResult<(usize, usize)> {
        // `group_name[1] if isinstance(group_name, tuple) and len(group_name) > 1`
        let mut group_name = match group_name {
            Value::Tuple(items) if items.len() > 1 => items[1].clone(),
            group_name => group_name.clone(),
        };
        // `group._groupby_type[group_depth] != 'boolean'` â€” a depth past the
        // list is an `IndexError`, like the Python index.
        let groupby_type = group.groupby_type().get(group_depth).ok_or_else(|| {
            OdooError::internal("IndexError: list index out of range (_groupby_type)")
        })?;
        if groupby_type != "boolean" && !group_name.is_truthy() {
            // `group_name = group_name or request.env._("Undefined")`
            group_name = Value::from("Undefined");
        }
        let (mut row, mut column) =
            self.write_group_header(row, column, &group_name, group, group_depth)?;

        // Recursively write sub-groups
        for (child_group_name, child_group) in group.children() {
            let (next_row, next_column) =
                self.write_group(row, column, child_group_name, child_group, group_depth + 1)?;
            row = next_row;
            column = next_column;
        }

        for record in group.data() {
            let (next_row, next_column) = self.write_row(row, column, record)?;
            row = next_row;
            column = next_column;
        }
        Ok((row, column))
    }

    /// `_write_row(row, column, data)`.
    fn write_row(&mut self, row: usize, column: usize, data: &[Value]) -> OdooResult<(usize, usize)> {
        let mut column = column;
        for value in data {
            self.base.write_cell(row, column, value.clone())?;
            column += 1;
        }
        Ok((row + 1, 0))
    }

    /// `_write_group_header(row, column, label, group, group_depth=0)`.
    fn write_group_header(
        &mut self,
        row: usize,
        column: usize,
        label: &Value,
        group: &GroupsTreeNode,
        group_depth: usize,
    ) -> OdooResult<(usize, usize)> {
        let aggregates = group.aggregated_values()?;

        // `label = '%s%s (%s)' % ('    ' * group_depth, label, group.count)`
        let label = format!("{}{} ({})", "    ".repeat(group_depth), label, group.count());
        self.base.write(row, column, Value::from(label), XlsxStyle::HeaderBold)?;

        let mut column = column;
        // No aggregates allowed in the first column because of the group title
        // (a clone: the writer is borrowed mutably inside the loop)
        let fields = self.base.fields.clone();
        for field in fields.iter().skip(1) {
            column += 1;
            let field_name = field.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let aggregated_value = aggregates.get(&field_name).cloned();
            let field_type = field.get("type").and_then(Value::as_str);
            let (cell, header_style) = if field_type == Some("monetary") {
                (aggregated_value.unwrap_or(null), XlsxStyle::HeaderBoldMonetary)
            } else if field_type == Some("float") {
                (aggregated_value.unwrap_or(null), XlsxStyle::HeaderBoldFloat)
            } else {
                // `aggregated_value = str(aggregated_value if aggregated_value
                // is not None else '')`
                let text = match aggregated_value {
                    Some(value) if !value.is_null() => value.to_string(),
                    _ => String::new(),
                };
                (Value::Str(text), XlsxStyle::HeaderBold)
            };
            self.base.write(row, column, cell, header_style)?;
        }
        Ok((row + 1, 0))
    }
}

// ---------------------------------------------------------------------------
// ExportFormat and the controllers
// ---------------------------------------------------------------------------

/// `ExportFormat` and its two concrete subclasses (`CSVExport(ExportFormat,
/// Controller)` and `ExcelExport(ExportFormat, Controller)`): Rust has no
/// mixin, so each format is a variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    /// `CSVExport`.
    Csv,
    /// `ExcelExport`.
    Excel,
}

impl ExportFormat {
    /// `content_type`: provides the format's content type.
    pub fn content_type(self) -> &'static str {
        match self {
            ExportFormat::Csv => "text/csv;charset=utf8",
            ExportFormat::Excel => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        }
    }

    /// `extension`.
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Csv => ".csv",
            ExportFormat::Excel => ".xlsx",
        }
    }

    /// `filename(base)`: creates a filename *without extension* for the item /
    /// format of model ``base``.
    pub async fn filename(self, req: &Request, base: &str) -> OdooResult<String> {
        let env = req.env()?;
        if !env.contains_model(base) {
            return Ok(base.to_string());
        }
        let model_description = ret_records(
            env.model("ir.model")
                .call("_get", &[Value::from(base)], &Object::new())
                .await?,
        )?
        .get("name")
        .await?
        .to_string();
        Ok(format!("{model_description} ({base})"))
    }

    /// `from_data(fields, columns_headers, rows)`: conversion method from
    /// Odoo's export data to whatever the current export class outputs.
    ///
    /// - `fields`: a list of fields to export
    /// - `rows`: the rows to export
    pub async fn from_data(
        self,
        req: &Request,
        fields: &[Object],
        columns_headers: &[String],
        rows: &ExportRows,
    ) -> OdooResult<Vec<u8>> {
        match self {
            ExportFormat::Csv => csv_from_data(columns_headers, rows).await,
            ExportFormat::Excel => {
                let mut xlsx_writer =
                    ExportXlsxWriter::new(req, fields.to_vec(), columns_headers.to_vec()).await?;
                xlsx_writer.write_header()?;
                let mut row_index = 1usize;
                for batch in rows.batches() {
                    // Python enumerates the lazy `ExportRows`; the port pulls
                    // the rows batch by batch (see the status file).
                    for row in rows.batch_rows(&batch).await? {
                        for (cell_index, cell_value) in row.iter().enumerate() {
                            xlsx_writer.write_cell(row_index, cell_index, cell_value.clone())?;
                        }
                        row_index += 1;
                    }
                }
                xlsx_writer.close()?;
                xlsx_writer
                    .value
                    .clone()
                    .ok_or_else(|| OdooError::internal("close() did not set value"))
            }
        }
    }

    /// `from_group_data(fields, columns_headers, groups)`.
    pub async fn from_group_data(
        self,
        req: &Request,
        fields: &[Object],
        columns_headers: &[String],
        groups: &GroupsTreeNode,
    ) -> OdooResult<Vec<u8>> {
        match self {
            ExportFormat::Csv => Err(OdooError::user("Exporting grouped data to csv is not supported.")),
            ExportFormat::Excel => {
                let mut xlsx_writer =
                    GroupExportXlsxWriter::new(req, fields.to_vec(), columns_headers.to_vec()).await?;
                xlsx_writer.write_header()?;
                let mut x = 1usize;
                let mut y = 0usize;
                for (group_name, group) in groups.children() {
                    let (next_x, next_y) = xlsx_writer.write_group(x, y, group_name, group, 0)?;
                    x = next_x;
                    y = next_y;
                }
                xlsx_writer.base.close()?;
                xlsx_writer
                    .base
                    .value
                    .clone()
                    .ok_or_else(|| OdooError::internal("close() did not set value"))
            }
        }
    }

    /// `base(data)`: the body shared by `web_export_csv` / `web_export_xlsx`.
    pub async fn base(self, req: &Request, data: &str) -> OdooResult<Response> {
        // params = json.loads(data)
        let params = Value::from_json(
            serde_json::from_str::<serde_json::Value>(data)
                .map_err(|e| OdooError::internal(format!("json.loads(data): {e}")))?,
        );
        // operator.itemgetter('model', 'fields', 'ids', 'domain', 'import_compat')(params)
        let model = params.str("model")?.to_string();
        let fields_value = params.req("fields")?.clone();
        let ids_value = params.req("ids")?.clone();
        let domain_value = params.req("domain")?.clone();
        let import_compat = params.bool("import_compat")?;

        // Python: `request.env[model]` â€” `KeyError` for an unknown model.
        let env = req.env()?;
        let model_recs = env.try_model(&model)?.with_context({
            // `with_context(import_compat=import_compat, **params.get('context', {}))`
            let mut context = params
                .get("context")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            context.insert("import_compat".into(), Value::from(import_compat));
            context
        });

        // if not Model._is_an_ordinary_table(): fields = [f for f in fields if f['name'] != 'id']
        let ordinary = ret_value(
            model_recs
                .call("_is_an_ordinary_table", &[], &Object::new())
                .await?,
        )?
        .is_truthy();
        let mut fields: Vec<Object> = fields_value
            .as_slice()
            .ok_or_else(|| OdooError::internal("params['fields'] must be a list"))?
            .iter()
            .map(|field| {
                field
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("params['fields'] must hold dicts"))
            })
            .collect::<OdooResult<Vec<_>>>()?;
        if !ordinary {
            fields.retain(|field| field.get("name").and_then(Value::as_str) != Some("id"));
        }

        // for field in fields: if 'type' not in field and field['name'] in Model._fields:
        //     field['type'] = Model._fields[field['name']].type
        let class = model_recs.class().clone();
        for field in &mut fields {
            if !field.contains_key("type") {
                if let Some(name) = field.get("name").and_then(Value::as_str) {
                    if let Some(field_def) = class.fields.get(name) {
                        field.insert("type".to_string(), Value::from(field_def.ty.python_name()));
                    }
                }
            }
        }

        let field_names: Vec<String> = fields
            .iter()
            .map(|field| {
                field
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| OdooError::internal("KeyError: 'name'"))
            })
            .collect::<OdooResult<Vec<_>>>()?;
        let columns_headers: Vec<String> = if import_compat {
            field_names.clone()
        } else {
            fields
                .iter()
                .map(|field| {
                    Ok(field
                        .get("label")
                        .ok_or_else(|| OdooError::internal("KeyError: 'label'"))?
                        .to_string()
                        .trim()
                        .to_string())
                })
                .collect::<OdooResult<Vec<_>>>()?
        };

        let records = if ids_value.is_truthy() {
            let ids = ids_value
                .to_ids()
                .ok_or_else(|| OdooError::internal("params['ids'] must be a list of ids"))?;
            model_recs.browse(ids)
        } else {
            ret_records(model_recs.call("search", &[domain_value.clone()], &Object::new()).await?)?
        };

        let groupby: Option<Vec<String>> = params
            .get("groupby")
            .and_then(Value::as_slice)
            .map(|items| items.iter().map(Value::to_string).collect());
        let has_groupby = groupby.as_ref().map(|groupby| !groupby.is_empty()).unwrap_or(false);

        let response_data: Vec<u8> = if !import_compat && has_groupby {
            let groupby = groupby.expect("checked above");
            // export_data has IDs as strings, but groups_data is in its native
            // type (int or string). We can't blindly cast the ID to an int, as
            // some models have string IDs â€” the port's ids are integers
            // (`Id::Db`), so the native id is the integer itself (see the
            // status file).
            let export_names: Vec<Value> = std::iter::once(Value::from(".id"))
                .chain(field_names.iter().map(String::as_str).map(Value::from))
                .collect();
            let export_value = ret_value(
                records
                    .call("export_data", &[Value::Array(export_names)], &Object::new())
                    .await?,
            )?;
            let export_data: Vec<Vec<Value>> = match export_value.get("datas").cloned() {
                Some(Value::Array(rows)) => rows
                    .into_iter()
                    .map(|row| match row {
                        Value::Array(cells) | Value::Tuple(cells) => Ok(cells),
                        other => Err(OdooError::internal(format!(
                            "export_data must return rows, got {}",
                            other.type_name()
                        ))),
                    })
                    .collect::<OdooResult<Vec<_>>>()?,
                Some(other) => {
                    return Err(OdooError::internal(format!(
                        "export_data must return 'datas', got {}",
                        other.type_name()
                    )))
                }
                None => Vec::new(),
            };
            // groupby_type = [Model._fields[x.split(':', 1)[0].split('.', 1)[0]].type for x in groupby]
            let groupby_type: Vec<String> = groupby
                .iter()
                .map(|x| {
                    let field_name =
                        x.splitn(2, ':').next().unwrap_or(x).splitn(2, '.').next().unwrap_or(x);
                    class
                        .fields
                        .get(field_name)
                        .map(|field| field.ty.python_name().to_string())
                        .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name}")))
                })
                .collect::<OdooResult<Vec<_>>>()?;
            let mut tree = GroupsTreeNode::new(
                model_recs.class().clone(),
                field_names.clone(),
                groupby.clone(),
                groupby_type,
            );
            let (search_domain, search_model) = if ids_value.is_truthy() {
                (
                    v!([v!(["id", "in", ids_value.clone()])]),
                    model_recs.with_context(vals! {"active_test": false}),
                )
            } else {
                (domain_value.clone(), model_recs.clone())
            };
            let groups_data = ret_value(
                search_model
                    .call(
                        "formatted_read_group",
                        &[
                            search_domain,
                            Value::from_vec(groupby.iter().cloned()),
                            v!(["__count", "id:array_agg"]),
                        ],
                        &Object::new(),
                    )
                    .await?,
            )?;

            // Build a map from record ID to its export rows. To preserve the
            // natural model order, base the data order on the result of
            // `export_data`, which comes from a `Model.search`. The ids are
            // keyed by their Python `str()` (the export ids are strings).
            let known_ids: HashSet<String> = records
                .ids()
                .iter()
                .filter_map(|id| match id {
                    Id::Db(id) => Some(id.to_string()),
                    Id::New(_) => None,
                })
                .collect();
            let mut record_rows: Vec<(String, Vec<Vec<Value>>)> = Vec::new();
            let mut current_id: Option<String> = None;
            for row in &export_data {
                let first = row.first();
                if first.map(Value::is_truthy).unwrap_or(false) {
                    // Python: `current_id = native_ids[row[0]]` (KeyError for
                    // an id outside of the search result)
                    let key = first.expect("checked above").to_string();
                    if !known_ids.contains(&key) {
                        return Err(OdooError::internal(format!("KeyError: {key}")));
                    }
                    current_id = Some(key.clone());
                    record_rows.push((key, Vec::new()));
                }
                let entry = match &current_id {
                    Some(key) => record_rows
                        .iter_mut()
                        .find(|(record_key, _)| record_key == key)
                        .map(|(_, rows)| rows)
                        .expect("just inserted"),
                    None => {
                        // Python: `record_rows[current_id]` with `current_id = None`
                        return Err(OdooError::internal("KeyError: None"));
                    }
                };
                entry.push(row[1..].to_vec());
            }

            // 1. Map each record ID to its group index
            let groups: Vec<Value> = groups_data
                .as_slice()
                .ok_or_else(|| OdooError::internal("formatted_read_group must return a list"))?
                .iter()
                .map(|group| group.get("id:array_agg").cloned().unwrap_or(null))
                .collect();
            let mut record_to_group: HashMap<String, Vec<usize>> = HashMap::new();
            for (group_index, ids) in groups.iter().enumerate() {
                for record_id in ids.as_slice().unwrap_or(&[]) {
                    record_to_group
                        .entry(record_id.to_string())
                        .or_default()
                        .push(group_index);
                }
            }

            // 2. Iterate on the result of `export_data` and assign each data to its right group
            let mut grouped_rows: Vec<Vec<Vec<Value>>> = vec![Vec::new(); groups.len()];
            for (record_key, rows) in &record_rows {
                for group_index in record_to_group.get(record_key).cloned().unwrap_or_default() {
                    grouped_rows[group_index].extend(rows.iter().cloned());
                }
            }

            // 3. Insert one leaf per group, providing the group information and its data
            for (group_info, group_rows) in groups_data
                .as_slice()
                .expect("checked above")
                .iter()
                .zip(grouped_rows.iter())
            {
                let group_info = group_info
                    .as_object()
                    .ok_or_else(|| OdooError::internal("formatted_read_group must return dicts"))?;
                tree.insert_leaf(group_info, group_rows.clone())?;
            }

            self.from_group_data(req, &fields, &columns_headers, &tree).await?
        } else {
            self.from_data(req, &fields, &columns_headers, &ExportRows::new(records.clone(), field_names.clone()))
                .await?
        };

        _logger().info(format!(
            "User {} exported {} {} records from {}. Fields: {}. {}: {}",
            req.env()?.user().int_ids()?.first().copied().unwrap_or_default(),
            records.ids().len(),
            records.model_name(),
            req.remote_addr().as_deref().unwrap_or(""),
            field_names.join(","),
            if ids_value.is_truthy() { "IDs sample" } else { "Domain" },
            if ids_value.is_truthy() {
                Value::from_vec(records.int_ids()?.into_iter().take(10)).py_repr()
            } else {
                domain_value.py_repr()
            },
        ));

        // TODO: call `clean_filename` directly in `content_disposition`?
        let filename =
            clean_filename_default(&format!("{}{}", self.filename(req, &model).await?, self.extension()));
        let disposition = content_disposition(&filename, "attachment")?;
        let mut response = Response::new(response_data);
        response.headers_mut().insert(
            "content-disposition",
            disposition
                .parse()
                .map_err(|e| OdooError::internal(format!("invalid Content-Disposition: {e}")))?,
        );
        response.headers_mut().insert(
            "content-type",
            self.content_type()
                .parse()
                .map_err(|e| OdooError::internal(format!("invalid Content-Type: {e}")))?,
        );
        Ok(response)
    }
}

/// The `except Exception` of `web_export_csv` / `web_export_xlsx`: log the
/// exception and raise an `InternalServerError` carrying the serialized
/// exception.
fn handle_export_exception(exc: OdooError) -> OdooError {
    _logger().error(format!("Exception during request handling.: {exc}"));
    // Python: `'data': serialize_exception(exc)` — the helper of
    // `odoo/http/dispatcher.py`.
    let data = Value::Object(odoo_http::dispatcher::serialize_exception(&exc, None, None));
    // Python: `raise InternalServerError(payload) from exc` — the port has no
    // generic HTTP exception; the payload becomes the internal error message.
    OdooError::internal(json_dumps(&Value::Object(vals!({
        "code": 0,
        "message": "Odoo Server Error",
        "data": data,
    }))))
}

/// `CSVExport.web_export_csv(data)`.
async fn web_export_csv(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let data = merged_params(&args).string("data")?;
    match ExportFormat::Csv.base(req, &data).await {
        Ok(response) => Ok(response),
        Err(exc) => Err(handle_export_exception(exc)),
    }
}

/// `ExcelExport.web_export_xlsx(data)`.
async fn web_export_xlsx(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let data = merged_params(&args).string("data")?;
    match ExportFormat::Excel.base(req, &data).await {
        Ok(response) => Ok(response),
        Err(exc) => Err(handle_export_exception(exc)),
    }
}

/// `Export.formats()`: returns all valid export formats.
///
/// :returns: for each export format, a pair of identifier and printable name
/// :rtype: [(str, str)]
async fn formats(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    // Python tries `import xlsxwriter`; the port has no xlsx writer (the
    // serialization of `ExportXlsxWriter` is a `todo!`), so the error the
    // Python reports for a missing xlsxwriter is reported here.
    let xlsx_error = "XlsxWriter 0.9.3 required";
    jsonrpc_result(
        req,
        &v!([
            v!({"tag": "xlsx", "label": "Excel Workbook (.xlsx)", "error": xlsx_error}),
            v!({"tag": "csv", "label": "Plain Text (.csv)"}),
        ]),
    )
    .await
}

/// `Export.get_fields(model, domain, prefix='', parent_name='',
/// import_compat=True, parent_field_type=None, parent_field=None,
/// exclude=None)`.
async fn get_fields(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let model = params.string("model")?;
    let domain = params.req("domain")?.clone();
    let prefix = params.opt_str("prefix")?.unwrap_or("").to_string();
    let parent_name = params.opt_str("parent_name")?.unwrap_or("").to_string();
    let import_compat = params.get("import_compat").map(Value::is_truthy).unwrap_or(true);
    let parent_field_type = params.opt_str("parent_field_type")?.map(str::to_string);
    let parent_field = params.opt::<Object>("parent_field")?;
    let exclude = params.opt::<Vec<String>>("exclude")?;

    let env = req.env()?;
    // Python: `Model = request.env[model]` â€” `KeyError` for an unknown model.
    let model_recs = env.try_model(&model)?;
    let mut fields: Object = ret_value(
        model_recs
            .call(
                "fields_get",
                &[],
                &vals!({"attributes": v!(["type", "string", "required", "relation_field", "default_export_compatible", "relation", "definition_record", "definition_record_field", "exportable", "readonly", "translate"])}),
            )
            .await?,
    )?
    .as_object()
    .cloned()
    .ok_or_else(|| OdooError::internal("fields_get must return a dict"))?;

    if import_compat {
        if parent_field_type.as_deref() == Some("many2one")
            || parent_field_type.as_deref() == Some("many2many")
        {
            let rec_name =
                ret_value(model_recs.call("_rec_name_fallback", &[], &Object::new()).await?)?
                    .to_string();
            // `fields = {'id': fields['id'], rec_name: fields[rec_name]}`
            let mut compat_fields = Object::new();
            compat_fields.insert(
                "id".to_string(),
                fields
                    .get("id")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: 'id'"))?,
            );
            compat_fields.insert(
                rec_name.clone(),
                fields
                    .get(&rec_name)
                    .cloned()
                    .ok_or_else(|| OdooError::internal(format!("KeyError: '{rec_name}'")))?,
            );
            fields = compat_fields;
        }
    } else {
        // `fields['.id'] = {**fields['id']}`
        fields.insert(
            ".id".to_string(),
            fields
                .get("id")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'id'"))?,
        );
    }

    // `fields['id']['string'] = request.env._('External ID')`
    if let Some(Value::Object(id_field)) = fields.get_mut("id") {
        id_field.insert("string".to_string(), Value::from("External ID"));
    }

    let ordinary = ret_value(
        model_recs
            .call("_is_an_ordinary_table", &[], &Object::new())
            .await?,
    )?
    .is_truthy();
    if !ordinary {
        fields.shift_remove("id");
    } else if let Some(mut parent_field) = parent_field {
        parent_field.insert("string".to_string(), Value::from("External ID"));
        let field_type = parent_field.get("field_type").cloned().unwrap_or(null);
        parent_field.insert("type".to_string(), field_type);
        fields.insert("id".to_string(), Value::Object(parent_field));
    }

    let mut exportable_fields: Object = Object::new();
    for (field_name, field) in &fields {
        if import_compat && field_name != "id" {
            if exclude
                .as_ref()
                .map(|exclude| exclude.iter().any(|name| name == field_name))
                .unwrap_or(false)
            {
                continue;
            }
            if field.get("readonly").map(Value::is_truthy).unwrap_or(false) {
                continue;
            }
        }
        if !field.get("exportable").map(Value::is_truthy).unwrap_or(true) {
            continue;
        }
        exportable_fields.insert(field_name.clone(), field.clone());
    }

    // `exportable_fields.update(self.env['ir.exports']._get_property_fields(fields, model, domain=domain))`
    let property_fields = ret_value(
        env.model("ir.exports")
            .call(
                "_get_property_fields",
                &[Value::Object(fields.clone()), Value::from(&model)],
                &vals! {"domain": domain.clone()},
            )
            .await?,
    )?;
    if let Value::Object(property_fields) = property_fields {
        for (field_name, field) in property_fields {
            exportable_fields.insert(field_name, field);
        }
    }

    // `fields_sequence = sorted(exportable_fields.items(), key=lambda field: field[1]['string'].lower())`
    let mut fields_sequence: Vec<(String, String, Object)> = exportable_fields
        .into_iter()
        .map(|(field_name, field)| {
            let field = field
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("fields_get must return dicts"))?;
            let key = field
                .get("string")
                .ok_or_else(|| OdooError::internal("KeyError: 'string'"))?
                .to_string()
                .to_lowercase();
            Ok((field_name, key, field))
        })
        .collect::<OdooResult<Vec<_>>>()?;
    fields_sequence.sort_by(|a, b| a.1.cmp(&b.1));

    let mut result: Vec<Value> = Vec::new();
    for (field_name, _key, field) in fields_sequence {
        let ident = format!("{prefix}{}{field_name}", if prefix.is_empty() { "" } else { "/" });
        let mut val = ident.clone();
        if field_name == "name"
            && import_compat
            && (parent_field_type.as_deref() == Some("many2one")
                || parent_field_type.as_deref() == Some("many2many"))
        {
            // Add name field when expand m2o and m2m fields in import-compatible mode
            val = prefix.clone();
        }
        let name = format!(
            "{parent_name}{}{}",
            if parent_name.is_empty() { "" } else { "/" },
            field
                .get("string")
                .ok_or_else(|| OdooError::internal("KeyError: 'string'"))?
                .to_string()
        );
        let mut field_dict = vals!({
            "id": ident.clone(),
            "string": name.clone(),
            "value": val.clone(),
            "children": false,
            "field_type": field.get("type").cloned().unwrap_or(null),
            "required": field.get("required").cloned().unwrap_or(null),
            "relation_field": field.get("relation_field").cloned().unwrap_or(null),
            "default_export": if import_compat {
                field.get("default_export_compatible").cloned().unwrap_or(null)
            } else {
                Value::Bool(false)
            },
            "translate": Value::Bool(field.get("translate").map(Value::is_truthy).unwrap_or(false)),
        });
        if ident.split('/').count() < 3 && field.contains_key("relation") {
            field_dict.insert("value".to_string(), Value::from(format!("{val}/id")));
            field_dict.insert(
                "params".to_string(),
                Value::Object(vals!({
                    "model": field.get("relation").cloned().unwrap_or(null),
                    "prefix": ident.clone(),
                    "name": name.clone(),
                    "parent_field": Value::Object(field),
                })),
            );
            field_dict.insert("children".to_string(), Value::Bool(true));
        }
        result.push(Value::Object(field_dict));
    }
    jsonrpc_result(req, &Value::Array(result)).await
}

/// `Export.namelist(model, export_id)`.
async fn namelist(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let model = params.string("model")?;
    let export_id = params.int("export_id")?;
    let env = req.env()?;
    let ir_exports = env.model("ir.exports");
    // Python: `export = self.env['ir.exports'].browse([export_id])`
    let export = ir_exports.browse(vec![Id::Db(export_id)]);
    // `export.export_fields.mapped('name')` — `mapped` is a recordset method,
    // called by name like the RPC layer does.
    let names = ret_value(
        export
            .recs("export_fields")
            .await?
            .call("mapped", &[v!("name")], &Object::new())
            .await?,
    )?;
    let fields = ret_value(
        ir_exports
            .call(
                "_get_fields_info",
                &[Value::from(model), names],
                &Object::new(),
            )
            .await?,
    )?;
    // `export.export_language_ids.filtered('active').mapped('code')`
    let active = ret_records(
        export
            .recs("export_language_ids")
            .await?
            .call("filtered", &[v!("active")], &Object::new())
            .await?,
    )?;
    let codes = ret_value(active.call("mapped", &[v!("code")], &Object::new()).await?)?;
    jsonrpc_result(
        req,
        &v!({
            "fields": fields,
            "export_languages": codes,
        }),
    )
    .await
}

/// `CSVExport.from_data(fields, columns_headers, rows)`.
async fn csv_from_data(columns_headers: &[String], rows: &ExportRows) -> OdooResult<Vec<u8>> {
    // Python: `fp = io.TextIOWrapper(io.BytesIO(), encoding='utf-8', newline='')`
    let mut out: Vec<u8> = Vec::new();
    // `writer.writerow(columns_headers)`
    write_csv_row(
        &mut out,
        &columns_headers.iter().map(|header| Value::from(header.as_str())).collect::<Vec<_>>(),
    );
    for batch in rows.batches() {
        for row in rows.batch_rows(&batch).await? {
            write_csv_row(&mut out, &csv_cells(&row)?);
        }
    }
    // `return fp.detach().getvalue()`
    Ok(out)
}

/// The cell conversions of `CSVExport.from_data`:
///
/// ```python
/// if d is None or d is False: d = ''
/// elif isinstance(d, bytes): d = d.decode()
/// # Spreadsheet apps tend to detect formulas on leading =, + and -
/// if isinstance(d, str) and d.startswith(('=', '-', '+')): d = "'" + d
/// ```
fn csv_cells(row: &[Value]) -> OdooResult<Vec<Value>> {
    row.iter()
        .map(|d| {
            let mut d = match d {
                Value::Null | Value::Bool(false) => Value::Str(String::new()),
                Value::Binary(bytes) => {
                    // `d.decode()` — UTF-8, strict
                    Value::Str(String::from_utf8(bytes.clone()).map_err(|e| {
                        OdooError::internal(format!("UnicodeDecodeError: {e}"))
                    })?)
                }
                other => other.clone(),
            };
            if let Value::Str(text) = &d {
                if text.starts_with('=') || text.starts_with('-') || text.starts_with('+') {
                    d = Value::Str(format!("'{text}"));
                }
            }
            Ok(d)
        })
        .collect()
}

/// One `writer.writerow(row)` of `csv.writer(fp, quoting=1)` (`QUOTE_ALL`):
/// every field is quoted, the embedded quotes are doubled, the fields are
/// joined by `,` and the line terminator is `\r\n` (the csv module defaults).
fn write_csv_row<'a>(out: &mut Vec<u8>, row: impl IntoIterator<Item = &'a Value>) {
    for (index, value) in row.into_iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        // Non-str values are `str()`-ed by the csv writer.
        let field = value.to_string();
        out.push(b'"');
        for character in field.chars() {
            if character == '"' {
                out.extend_from_slice(b"\"\"");
            } else {
                let mut buffer = [0u8; 4];
                out.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
            }
        }
        out.push(b'"');
    }
    out.extend_from_slice(b"\r\n");
}

/// The routes of `export.py`, in the order of the Python file.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();

    // Export.formats
    routes.push(Route {
        path: "/web/export/formats",
        methods: &[],
        type_: RouteType::JsonRpc,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(formats),
    });

    // Export.get_fields
    routes.push(Route {
        path: "/web/export/get_fields",
        methods: &[],
        type_: RouteType::JsonRpc,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(get_fields),
    });

    // Export.namelist
    routes.push(Route {
        path: "/web/export/namelist",
        methods: &[],
        type_: RouteType::JsonRpc,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(namelist),
    });

    // CSVExport.web_export_csv
    routes.push(Route {
        path: "/web/export/csv",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(web_export_csv),
    });

    // ExcelExport.web_export_xlsx
    routes.push(Route {
        path: "/web/export/xlsx",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(web_export_xlsx),
    });

    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::model_class::ModelMeta;

    /// A model class with an aggregated `amount` (sum), an aggregated `qty`
    /// (max) and a plain `name`.
    fn test_model() -> Arc<ModelClass> {
        let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
        class.fields.insert("name".into(), FieldDef::char("name"));
        class.fields.insert("amount".into(), FieldDef::float("amount").aggregator("sum"));
        class.fields.insert("qty".into(), FieldDef::integer("qty").aggregator("max"));
        Arc::new(class)
    }

    /// `OPERATOR_MAPPING` â€” `max` skips the `None`s and is `None` when empty
    /// (`none_values_filtered` + `allow_empty_iterable`).
    #[test]
    fn test_aggregate_max() {
        let data = vec![Some(null), Some(Value::from(3)), Some(Value::from(5.5)), Some(null)];
        assert_eq!(aggregate_max(&data).unwrap(), Some(Value::from(5.5)));
        // equal values keep the first, like Python `max`
        let data = vec![Some(Value::from(2)), Some(Value::from(2))];
        assert_eq!(aggregate_max(&data).unwrap(), Some(Value::from(2)));
        assert_eq!(aggregate_max(&[Some(null), Some(null)]).unwrap(), None);
        assert_eq!(aggregate_max(&[]).unwrap(), None);
    }

    /// `OPERATOR_MAPPING` — `min`.
    #[test]
    fn test_aggregate_min() {
        let data = vec![Some(null), Some(Value::from(3)), Some(Value::from(1.5))];
        assert_eq!(aggregate_min(&data).unwrap(), Some(Value::from(1.5)));
        assert_eq!(aggregate_min(&[]).unwrap(), None);
    }

    /// `OPERATOR_MAPPING` â€” `sum` keeps the int-ness and raises on `None`.
    #[test]
    fn test_aggregate_sum() {
        assert_eq!(
            aggregate_sum(&[Some(Value::from(1)), Some(Value::from(2))]).unwrap(),
            Some(Value::from(3))
        );
        assert_eq!(
            aggregate_sum(&[Some(Value::from(1.5)), Some(Value::from(2))]).unwrap(),
            Some(Value::Float(3.5))
        );
        assert_eq!(aggregate_sum(&[]).unwrap(), Some(Value::Int(0)));
        // `0 + None` raises TypeError
        assert!(aggregate_sum(&[None]).is_err());
        assert!(aggregate_sum(&[Some(Value::from("a"))]).is_err());
    }

    /// `OPERATOR_MAPPING` â€” `bool_and` / `bool_or` (`all` / `any`).
    #[test]
    fn test_aggregate_all_any() {
        let data = vec![Some(Value::Bool(true)), Some(Value::Bool(true))];
        assert_eq!(aggregate_all(&data).unwrap(), Some(Value::Bool(true)));
        let data = vec![Some(Value::Bool(true)), Some(Value::Bool(false))];
        assert_eq!(aggregate_all(&data).unwrap(), Some(Value::Bool(false)));
        // None is falsy
        let data = vec![None, Some(Value::Bool(true))];
        assert_eq!(aggregate_all(&data).unwrap(), Some(Value::Bool(false)));
        assert_eq!(aggregate_any(&data).unwrap(), Some(Value::Bool(true)));
        // empty iterables
        assert_eq!(aggregate_all(&[]).unwrap(), Some(Value::Bool(true)));
        assert_eq!(aggregate_any(&[]).unwrap(), Some(Value::Bool(false)));
    }

    /// `_get_aggregated_field_names`: nested and unknown fields are skipped,
    /// `.id` is renamed, only fields with an aggregator are kept.
    #[test]
    fn test_get_aggregated_field_names() {
        let class = test_model();
        let tree = GroupsTreeNode::new(
            class,
            vec![
                "name".into(),
                "amount".into(),
                "line_ids/amount".into(),
                ".id".into(),
                "unknown".into(),
                "qty".into(),
            ],
            vec![],
            vec![],
        );
        assert_eq!(tree.get_aggregated_field_names(), vec!["amount", "qty"]);
    }

    /// `aggregated_values` of a leaf: the columns are transposed and `''`
    /// blanks are filtered out by `_get_aggregate`.
    #[test]
    fn test_aggregated_values_leaf() {
        let mut tree = GroupsTreeNode::new(
            test_model(),
            vec!["name".into(), "amount".into(), "qty".into()],
            vec![],
            vec![],
        );
        tree.data.push(vec![Value::from("x"), Value::from(2.0), Value::from(7)]);
        tree.data.push(vec![Value::from(""), Value::from(3.0), Value::from("")]);
        let values = tree.aggregated_values().unwrap();
        assert_eq!(values.get("amount"), Some(&Value::from(5.0)));
        assert_eq!(values.get("qty"), Some(&Value::from(7)));
        assert_eq!(values.get("name"), None);
    }

    /// `insert_leaf` / `child`: the tree is built in group order, counts
    /// accumulate along the path and leaves hold the data.
    #[test]
    fn test_insert_leaf_tree() {
        let mut tree = GroupsTreeNode::new(
            test_model(),
            vec!["amount".into()],
            vec!["categ_id".into(), "company_id".into()],
            vec!["many2one".into(), "many2one".into()],
        );

        // two top-level groups, the first with two sub-groups
        tree.insert_leaf(
            &vals!({
                "categ_id": v!([1, "One"]),
                "company_id": v!([1, "Company One"]),
                "__count": 2,
            }),
            vec![vec![Value::from(2.0)]],
        )
        .unwrap();
        tree.insert_leaf(
            &vals!({
                "categ_id": v!([1, "One"]),
                "company_id": v!([2, "Company Two"]),
                "__count": 3,
            }),
            vec![vec![Value::from(3.0)]],
        )
        .unwrap();
        tree.insert_leaf(
            &vals!({
                "categ_id": v!([2, "Two"]),
                "company_id": v!([1, "Company One"]),
                "__count": 5,
            }),
            vec![vec![Value::from(4.0)]],
        )
        .unwrap();

        assert_eq!(tree.count(), 10);
        let children = tree.children();
        assert_eq!(children.len(), 2);
        // insertion order of the top-level groups
        assert_eq!(children[0].0, v!([1, "One"]));
        assert_eq!(children[1].0, v!([2, "Two"]));
        // counts accumulate down the path
        assert_eq!(children[0].1.count(), 5);
        assert_eq!(children[1].1.count(), 5);
        // the leaf of (One, Company One) holds its data
        let leaf = &children[0].1.children()[0].1;
        assert_eq!(leaf.count(), 2);
        assert_eq!(leaf.data(), &[vec![Value::from(2.0)]]);
        assert_eq!(leaf.aggregated_values().unwrap().get("amount"), Some(&Value::from(2.0)));

        // `child` returns the same node for an existing key
        let mut same_key_tree = GroupsTreeNode::new(
            Arc::new(ModelClass::new("test.model", ModelMeta::new("test.model"))),
            vec![],
            vec![],
            vec![],
        );
        same_key_tree.child(v!([1, "One"]));
        same_key_tree.child(v!([1, "One"]));
        assert_eq!(same_key_tree.children().len(), 1);
    }

    /// `_get_avg_aggregate`: the weighted average over the children.
    #[test]
    fn test_avg_aggregate_over_children() {
        let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
        class.fields.insert("amount".into(), FieldDef::float("amount").aggregator("avg"));
        let mut tree = GroupsTreeNode::new(
            Arc::new(class),
            vec!["amount".into()],
            vec!["x".into()],
            vec!["char".into()],
        );

        tree.insert_leaf(
            &vals!({"x": v!([1, "One"]), "__count": 2}),
            vec![vec![Value::from(4.0)], vec![Value::from(6.0)]],
        )
        .unwrap();
        tree.insert_leaf(
            &vals!({"x": v!([2, "Two"]), "__count": 3}),
            vec![vec![Value::from(3.0)], vec![Value::Float(0.0)], vec![Value::Float(0.0)]],
        )
        .unwrap();

        // leaf (1): (4 + 6) / 2 = 5; leaf (2): 3 / 3 = 1
        let values = tree.children()[0].1.aggregated_values().unwrap();
        assert_eq!(values.get("amount"), Some(&Value::Float(5.0)));
        // the parent aggregates the child sums weighted by their counts:
        // (5 * 2 + 1 * 3) / 5 = 2.6
        let values = tree.aggregated_values().unwrap();
        assert_eq!(values.get("amount"), Some(&Value::Float(2.6)));
    }

    /// An unsupported aggregator warns and aggregates to `None`.
    #[test]
    fn test_unsupported_aggregator() {
        let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
        class.fields.insert("amount".into(), FieldDef::float("amount").aggregator("xx"));
        let mut tree = GroupsTreeNode::new(Arc::new(class), vec!["amount".into()], vec![], vec![]);
        tree.data.push(vec![Value::from(1.0)]);
        let values = tree.aggregated_values().unwrap();
        assert_eq!(values.get("amount"), Some(&null));
    }

    /// `monetary_num_format` follows the `res.currency` decimal places.
    #[test]
    fn test_monetary_num_format() {
        let writer = ExportXlsxWriter {
            fields: Vec::new(),
            columns_headers: Vec::new(),
            decimal_places: 2,
            content: XlsxContent::default(),
            value: None,
        };
        assert_eq!(writer.monetary_num_format(), "#,##0.00");
        let writer = ExportXlsxWriter {
            fields: Vec::new(),
            columns_headers: Vec::new(),
            decimal_places: 3,
            content: XlsxContent::default(),
            value: None,
        };
        assert_eq!(writer.monetary_num_format(), "#,##0.000");
    }

    /// `write_cell`: the binary â†’ base64, container â†’ `str()`, `\r` â†’ space and
    /// monetary style conversions.
    #[test]
    fn test_write_cell() {
        let mut writer = ExportXlsxWriter {
            fields: vec![vals!({"name": "amount", "type": "monetary"}), vals!({"name": "note", "type": "char"})],
            columns_headers: vec!["amount".into(), "note".into()],
            decimal_places: 2,
            content: XlsxContent::default(),
            value: None,
        };
        writer.write_cell(1, 0, Value::from(12.5)).unwrap();
        writer.write_cell(1, 1, Value::from("a\rb")).unwrap();
        writer.write_cell(2, 1, Value::binary(b"raw")).unwrap();
        writer.write_cell(2, 0, Value::Str("<b>x</b>".into())).unwrap();
        let cells = &writer.content.cells;
        assert_eq!(cells[1][0].as_ref().unwrap().style, XlsxStyle::Monetary);
        assert_eq!(cells[1][0].as_ref().unwrap().value, Value::from(12.5));
        assert_eq!(cells[1][1].as_ref().unwrap().value, Value::from("a b"));
        assert_eq!(cells[2][1].as_ref().unwrap().style, XlsxStyle::Base);
        assert_eq!(cells[2][1].as_ref().unwrap().value, Value::Str("cmF3".into()));
    }

    /// `close()`: the recorded cells serialize into the xlsx zip container
    /// (`self.workbook.close(); self.value = self.output.getvalue()`).
    #[test]
    fn test_close_serializes_the_workbook() {
        let mut writer = ExportXlsxWriter {
            fields: vec![vals!({"name": "amount", "type": "monetary"})],
            columns_headers: vec!["amount".into()],
            decimal_places: 2,
            content: XlsxContent::default(),
            value: None,
        };
        writer.write_header().unwrap();
        writer.write_cell(1, 0, Value::from(12.5)).unwrap();
        writer.write(2, 0, Value::from("ACME"), XlsxStyle::Base).unwrap();
        writer.write(3, 0, Value::Bool(true), XlsxStyle::HeaderBold).unwrap();
        writer.close().unwrap();
        let bytes = writer.value.expect("close() stores the serialized workbook");
        // an xlsx file is a zip container (the PK magic of the local header)
        assert_eq!(&bytes[..2], b"PK", "the workbook serializes as a zip container");
    }

    /// The CSV cell conversions (`from_data` of `CSVExport`).
    #[test]
    fn test_csv_cells() {
        let row = vec![
            Value::Str("plain".into()),
            Value::Null,
            Value::Bool(false),
            Value::Str("=cmd".into()),
            Value::Str("-1".into()),
            Value::Str("+1".into()),
            Value::from(2.5),
            Value::Bool(true),
            Value::binary(b"bytes"),
        ];
        assert_eq!(
            csv_cells(&row).unwrap(),
            vec![
                Value::Str("plain".into()),
                Value::Str("".into()),
                Value::Str("".into()),
                Value::Str("'=cmd".into()),
                Value::Str("'-1".into()),
                Value::Str("'+1".into()),
                Value::from(2.5),
                Value::Bool(true),
                Value::Str("bytes".into()),
            ]
        );
    }

    /// `csv.writer(fp, quoting=1)` â€” QUOTE_ALL with the doubled quotes and the
    /// `\r\n` line terminator.
    #[test]
    fn test_write_csv_row() {
        let mut out = Vec::new();
        write_csv_row(&mut out, &vec![Value::from("a"), Value::from(1)]);
        assert_eq!(out, b"\"a\",\"1\"\r\n");

        out.clear();
        write_csv_row(&mut out, &vec![Value::from("he said \"hi\""), Value::Str("".into())]);
        assert_eq!(out, b"\"he said \"\"hi\"\"\",\"\"\r\n");

        out.clear();
        write_csv_row(&mut out, &Vec::<Value>::new());
        assert_eq!(out, b"\r\n");
    }
}
