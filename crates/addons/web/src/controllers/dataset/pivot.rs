//! Port of `odoo/addons/web/controllers/pivot.py` (unit web-ctl-dataset).
//!
//! The `TableExporter` controller: `/web/pivot/export_xlsx`, the xlsx export
//! of the pivot table view. The workbook is written with `rust_xlsxwriter`
//! (the port of the Python `xlsxwriter`, `in_memory` mode being the default
//! of the crate).

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_tools::osutil;

use super::{merged_params, required_kw};

/// The routes of `pivot.py`, in declaration order.
pub fn defs() -> Vec<Route> {
    vec![
        // TableExporter.export_xlsx
        Route {
            path: "/web/pivot/export_xlsx",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(export_xlsx),
        },
    ]
}

/// `export_xlsx(data, **kw)`: the xlsx export of the pivot table described by
/// the `data` payload (`title`, `col_group_headers`, `measure_headers`,
/// `rows`, `measure_count`, `model`).
///
/// Python builds the workbook with `xlsxwriter` (`in_memory`), writes the col
/// group headers, the measure headers and the data rows, then answers
/// `make_response(xlsx_data, headers=[Content-Type xlsx,
/// Content-Disposition content_disposition(filename + '.xlsx')])`.
async fn export_xlsx(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    // (the handler contract only needs the params; Python's
    // `request.make_response` is the direct `Response::with` of the port)
    let _ = req;
    let params = merged_params(&args);
    let data = required_kw(&params, "data", "export_xlsx")?.clone();

    // Python: `jdata = json.load(data) if isinstance(data, FileStorage) else
    //     json.loads(data)` — an uploaded file is an object carrying
    // `filename`/`content_type`/`data` here (http-core's shape, see the
    // status file).
    let jdata = if data.as_object().is_some_and(|dict| dict.contains_key("filename")) {
        let bytes = data.binary("data")?;
        let text = std::str::from_utf8(bytes)
            .map_err(|e| OdooError::internal(format!("the uploaded data is not UTF-8: {e}")))?;
        odoo_tools::json::scriptsafe.loads(text)?
    } else {
        let text = data.as_str().ok_or_else(|| {
            OdooError::internal(format!("json.loads expects a string, got {}", data.type_name()))
        })?;
        odoo_tools::json::scriptsafe.loads(text)?
    };

    // Python: `if not jdata: raise UnprocessableEntity(_('No data to export'))`
    // (werkzeug's 422 — the port maps it to a ValidationError, which carries
    // the same HTTP status; see the status file).
    if !jdata.is_truthy() {
        return Err(OdooError::validation("No data to export"));
    }

    let key = |name: &str| jdata.get(name).cloned().ok_or_else(|| OdooError::internal(format!("KeyError: {name:?}")));
    let title =
        String::from_value(jdata.get("title").ok_or_else(|| OdooError::internal("KeyError: 'title'"))?)?;

    // Python: `workbook = xlsxwriter.Workbook(output, {'in_memory': True})`;
    // `worksheet = workbook.add_worksheet(jdata['title'])`
    let mut workbook = rust_xlsxwriter::Workbook::new();
    let worksheet = workbook.add_worksheet();
    worksheet.set_name(&title).map_err(xlsx_error)?;
    // header_bold = workbook.add_format({'bold': True, 'pattern': 1, 'bg_color': '#AAAAAA'})
    // header_plain = workbook.add_format({'pattern': 1, 'bg_color': '#AAAAAA'})
    // bold = workbook.add_format({'bold': True})
    let header_bold = rust_xlsxwriter::Format::new()
        .set_bold()
        .set_background_color(rust_xlsxwriter::Color::RGB(0xAAAAAA));
    let header_plain =
        rust_xlsxwriter::Format::new().set_background_color(rust_xlsxwriter::Color::RGB(0xAAAAAA));
    let bold = rust_xlsxwriter::Format::new().set_bold();

    // measure_count = min(jdata['measure_count'], 100000)
    let measure_count = key("measure_count")?
        .to_i64()
        .ok_or_else(|| OdooError::internal("measure_count is not a number"))?;
    let measure_count = measure_count.min(100_000);

    // Step 1: writing col group headers
    let col_group_headers: Vec<Value> = Vec::<Value>::from_value(&key("col_group_headers")?)?;
    // x,y: current coordinates; carry: queue containing cell information when
    // a cell has a >= 2 height and the drawing code needs to add empty cells
    // below (`{'x': .., 'height': ..}` dicts)
    let mut x = 1usize;
    let mut y = rust_xlsxwriter::RowNum::default();
    let mut carry: std::collections::VecDeque<(usize, i64)> = std::collections::VecDeque::new();
    for (i, header_row) in col_group_headers.iter().enumerate() {
        write_pivot_cell(worksheet, i as u32, 0, &v!(""), Some(&header_plain))?;
        let header_row = Vec::<Value>::from_value(header_row)?;
        for header in &header_row {
            while carry.front().is_some_and(|(cell_x, _)| *cell_x == x) {
                let (_, height) = carry.pop_front().expect("checked above");
                for j in 0..measure_count {
                    write_pivot_cell(worksheet, y, (x + j as usize) as u16, &v!(""), Some(&header_plain))?;
                }
                if height > 1 {
                    carry.push_back((x, height - 1));
                }
                x += measure_count as usize;
            }
            let width = header
                .get("width")
                .and_then(Value::to_i64)
                .ok_or_else(|| OdooError::internal("KeyError: 'width'"))?
                .min(100_000) as usize;
            let header_title = header.get("title").cloned().unwrap_or(null);
            for j in 0..width {
                let title = if j == 0 { header_title.clone() } else { v!("") };
                write_pivot_cell(worksheet, y, (x + j) as u16, &title, Some(&header_plain))?;
            }
            if header.get("height").and_then(Value::to_i64).unwrap_or(0) > 1 {
                carry.push_back((x, header.get("height").and_then(Value::to_i64).unwrap_or(0) - 1));
            }
            x += width;
        }
        while carry.front().is_some_and(|(cell_x, _)| *cell_x == x) {
            let (_, height) = carry.pop_front().expect("checked above");
            for j in 0..measure_count {
                write_pivot_cell(worksheet, y, (x + j as usize) as u16, &v!(""), Some(&header_plain))?;
            }
            if height > 1 {
                carry.push_back((x, height - 1));
            }
            x += measure_count as usize;
        }
        x = 1;
        y += 1;
    }

    // Step 2: writing measure headers
    let measure_headers: Vec<Value> = Vec::<Value>::from_value(&key("measure_headers")?)?;
    if !measure_headers.is_empty() {
        write_pivot_cell(worksheet, y, 0, &v!(""), Some(&header_plain))?;
        for measure in &measure_headers {
            let is_bold = measure.get("is_bold").map(Value::is_truthy).unwrap_or(false);
            let style = if is_bold { &header_bold } else { &header_plain };
            let title = measure.get("title").cloned().unwrap_or(null);
            write_pivot_cell(worksheet, y, x as u16, &title, Some(style))?;
            x += 1;
        }
        // `x, y = 1, y + 1` — the x reset of Step 4 is its fresh binding below
        y += 1;
        // set minimum width of cells to 16 which is around 88px
        // (`worksheet.set_column(0, len(measure_headers), 16)`)
        for column in 0..=measure_headers.len() {
            worksheet
                .set_column_width(column as u16, 16.0)
                .map_err(xlsx_error)?;
        }
    }

    // Step 4: writing data (`x = 0` outside the loop, `x, y = 0, y + 1` at the
    // end: the port resets `x` at the top of each row instead)
    for row in Vec::<Value>::from_value(&key("rows")?)? {
        let mut x = 0usize;
        // `worksheet.write(y, x, f"{row['indent'] * '     '}{row['title']}", header_plain)`
        let indent = row.get("indent").and_then(Value::to_i64).unwrap_or(0).max(0) as usize;
        let row_title = row.get("title").cloned().unwrap_or(null).to_string();
        let title = Value::from(format!("{}{}", "     ".repeat(indent), row_title));
        write_pivot_cell(worksheet, y, x as u16, &title, Some(&header_plain))?;
        for cell in Vec::<Value>::from_value(&row.get("values").cloned().unwrap_or(v!([])))? {
            x += 1;
            let value = cell.get("value").cloned().unwrap_or(null);
            if cell.get("is_bold").map(Value::is_truthy).unwrap_or(false) {
                write_pivot_cell(worksheet, y, x as u16, &value, Some(&bold))?;
            } else {
                write_pivot_cell(worksheet, y, x as u16, &value, None)?;
            }
        }
        y += 1;
    }

    // Python: `workbook.close(); xlsx_data = output.getvalue()`
    let xlsx_data = workbook.save_to_buffer().map_err(xlsx_error)?;
    // filename = osutil.clean_filename(_("Pivot %(title)s (%(model_name)s)", ...))
    let model_name =
        String::from_value(jdata.get("model").ok_or_else(|| OdooError::internal("KeyError: 'model'"))?)?;
    let filename = pivot_filename(&title, &model_name);
    let disposition = odoo_http::stream::content_disposition(&format!("{filename}.xlsx"), "attachment")?;
    let (_, mut headers, _) = Response::new(ResponseBody::Empty).into_parts();
    for (name, value) in [
        (
            "Content-Type",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        ("Content-Disposition", disposition.as_str()),
    ] {
        let parsed = value
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid header {name:?}: {e}")))?;
        headers.insert(name, parsed);
    }
    Ok(Response::with(xlsx_data, 200, headers))
}

/// `worksheet.write(row, column, value, style_or_none)` of the pivot export:
/// the value types the payload carries (strings, numbers, booleans).
fn write_pivot_cell(
    worksheet: &mut rust_xlsxwriter::Worksheet,
    row: rust_xlsxwriter::RowNum,
    column: rust_xlsxwriter::ColNum,
    value: &Value,
    format: Option<&rust_xlsxwriter::Format>,
) -> OdooResult<()> {
    let result = match (value, format) {
        (Value::Bool(b), Some(format)) => worksheet.write_boolean_with_format(row, column, *b, format),
        (Value::Int(i), Some(format)) => worksheet.write_number_with_format(row, column, *i as f64, format),
        (Value::Float(f), Some(format)) => worksheet.write_number_with_format(row, column, *f, format),
        (other, Some(format)) => worksheet.write_string_with_format(row, column, other.to_string(), format),
        (Value::Bool(b), None) => worksheet.write_boolean(row, column, *b),
        (Value::Int(i), None) => worksheet.write_number(row, column, *i as f64),
        (Value::Float(f), None) => worksheet.write_number(row, column, *f),
        (other, None) => worksheet.write_string(row, column, other.to_string()),
    };
    result.map_err(xlsx_error)?;
    Ok(())
}

/// `rust_xlsxwriter::XlsxError` as an internal error.
fn xlsx_error(error: rust_xlsxwriter::XlsxError) -> OdooError {
    OdooError::internal(format!("xlsx error: {error}"))
}

/// `osutil.clean_filename(_("Pivot %(title)s (%(model_name)s)", title=...,
/// model_name=...)) + '.xlsx'` — the filename of the download
/// (`pivot.py:92-95`).
fn pivot_filename(title: &str, model_name: &str) -> String {
    let name = osutil::clean_filename(&format!("Pivot {title} ({model_name})"), "");
    format!("{name}.xlsx")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The filename rule of the export (`pivot.py:92-95`):
    /// `clean_filename(_("Pivot %(title)s (%(model_name)s)", ...)) + '.xlsx'`.
    #[test]
    fn test_pivot_filename() {
        let filename = pivot_filename("Partners", "res.partner");
        assert!(filename.starts_with("Pivot Partners (res.partner)"), "{filename}");
        assert!(filename.ends_with(".xlsx"), "{filename}");
        // the problematic characters are cleaned away (`clean_filename`)
        let filename = pivot_filename("a/b\\c:d*e", "res.partner");
        assert!(!filename.contains('/'), "{filename}");
        assert!(!filename.contains('\\'), "{filename}");
    }

    /// The payload parsing: a JSON string is `json.loads`ed; an uploaded file
    /// (the `filename`-carrying object of the port) is read as bytes first.
    #[test]
    fn test_jdata_shapes() {
        // the JSON-string form
        let text = "{\"title\": \"Pivot\"}";
        let jdata = odoo_tools::json::scriptsafe.loads(text).unwrap();
        assert_eq!(jdata.get("title"), Some(&Value::from("Pivot")));
        // the empty payload is refused (`No data to export`)
        let jdata = odoo_tools::json::scriptsafe.loads("[]").unwrap();
        assert!(!jdata.is_truthy());
    }
}
