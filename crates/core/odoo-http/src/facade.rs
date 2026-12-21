//! Port of `odoo/http/_facade.py` (unit: http-core).
//!
//! The Python file exists to wrap the werkzeug objects in "safe" proxies
//! (`Authorization`, `Headers`, `ResponseCacheControl`, `ResponseStream`,
//! `SafeResponse`, `HTTPRequest`) and to monkey-patch werkzeug
//! (`HTTPException.get_response`, `werkzeug.exceptions.abort`). werkzeug has
//! no equivalent here (docs/HTTP_DESIGN.md §11): the proxied classes are
//! dropped, replaced by the `http` crate's types and the port's own
//! [`crate::response::Response`] / [`crate::requestlib::Request`] — see the
//! status file, Dropped. What survives without the proxies is ported: the
//! size constants (also re-imported by `requestlib`) and `abort`.

use odoo::prelude::*;

/// `DEFAULT_MAX_CONTENT_LENGTH`: the maximum size of a request body
/// (`httprequest.max_content_length`), 128MiB.
pub const DEFAULT_MAX_CONTENT_LENGTH: u64 = 128 * 1024 * 1024; // 128MiB

/// `MAX_FORM_SIZE`: the maximum in-memory size of a form
/// (`httprequest.max_form_memory_size`), 10MiB.
pub const MAX_FORM_SIZE: u64 = 10 * 1024 * 1024; // 10MiB

/// `abort(status, ...)`: raise the HTTP error of the given status.
///
/// Python raises a werkzeug `HTTPException` through the monkey-patched
/// `abort`; Rust has no exceptions, so the equivalent `OdooError` is
/// returned for the caller to `?`. Only the statuses the error taxonomy of
/// the port can represent are mapped (403 -> `AccessError`, 404 ->
/// `MissingError`, 409 -> `LockError`, 422 -> `UserError`); anything else is
/// a `todo!` (see the status file).
pub fn abort(status: u16, description: Option<&str>) -> OdooError {
    match status {
        403 => OdooError::access(description.unwrap_or(
            "The server could not verify that you are authorized to access the URL requested.",
        )),
        404 => OdooError::missing(description.unwrap_or(
            "The requested URL was not found on the server. \
             If you entered the URL manually please check your spelling and try again.",
        )),
        409 => OdooError::lock(description.unwrap_or(
            "A conflict happened while processing the request (the resource is locked).",
        )),
        422 => OdooError::user(description.unwrap_or(
            "The server could not process the request (it is not valid or cannot be handled).",
        )),
        _ => todo!("TODO(port): _facade.py:286 abort({status}) has no OdooError variant for this HTTP status"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ported constants, as in the Python file.
    #[test]
    fn test_constants() {
        assert_eq!(DEFAULT_MAX_CONTENT_LENGTH, 128 * 1024 * 1024);
        assert_eq!(MAX_FORM_SIZE, 10 * 1024 * 1024);
    }

    /// `abort` maps the statuses the error taxonomy can represent; the
    /// descriptions are the werkzeug ones.
    #[test]
    fn test_abort() {
        assert_eq!(abort(404, None).http_status(), 404);
        assert!(abort(404, Some("gone")).to_string().contains("gone"));
        assert_eq!(abort(403, None).http_status(), 403);
        assert_eq!(abort(409, None).http_status(), 409);
        assert_eq!(abort(422, None).http_status(), 422);
    }
}
