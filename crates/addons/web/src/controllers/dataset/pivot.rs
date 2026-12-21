//! Port of `odoo/addons/web/controllers/pivot.py` (unit web-ctl-dataset).
//!
//! The `TableExporter` controller: `/web/pivot/export_xlsx`, the xlsx export
//! of the pivot table view. The workbook itself is written with `xlsxwriter`
//! in Python; the `web` addon has no xlsx writer available (see the status
//! file), so the workbook section is a `todo!()` while the route, the payload
//! parsing and the filename/content-type rules are ported.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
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

    // Python: `worksheet = workbook.add_worksheet(jdata['title'])`,
    // `measure_count = min(jdata['measure_count'], 100000)`, then Steps 1-4
    // (the col group headers with their carry queue, the measure headers and
    // the data rows), `workbook.close()`, and the response below. No xlsx
    // writer is available to the `web` addon (the workspace carries none;
    // `rust_xlsxwriter` would be needed) — see the status file.
    let _ = req;
    let title =
        String::from_value(jdata.get("title").ok_or_else(|| OdooError::internal("KeyError: 'title'"))?)?;
    let model_name =
        String::from_value(jdata.get("model").ok_or_else(|| OdooError::internal("KeyError: 'model'"))?)?;
    let filename = pivot_filename(&title, &model_name);
    let _ = filename;
    todo!("TODO(port): pivot.py:24 writes the workbook with xlsxwriter (needs an xlsx writer dependency, e.g. rust_xlsxwriter); the response headers follow at pivot.py:93")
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
