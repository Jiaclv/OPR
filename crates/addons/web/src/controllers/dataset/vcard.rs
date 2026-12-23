//! Port of `odoo/addons/web/controllers/vcard.py` (unit web-ctl-dataset).
//!
//! The `Partner` controller: the vCard download of `res.partner` records. The
//! vCard content itself is `res.partner._get_vcard_file` (the model unit of
//! the `web` addon); the controller only picks the single/zip shapes apart.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_http::stream::content_disposition;
use odoo_orm::identifiers::Id;
use odoo_orm::records::Records;

use super::{merged_params, response_with_headers, ret_value};

/// The routes of `vcard.py`, in declaration order (one route per path of the
/// Python decorator).
pub fn defs() -> Vec<Route> {
    vec![
        // Partner.download_vcard
        Route {
            path: "/web_enterprise/partner/<model(\"res.partner\"):partner>/vcard",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(download_vcard),
        },
        Route {
            path: "/web/partner/vcard",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(download_vcard),
        },
    ]
}

/// `download_vcard(partner_ids=None, partner=None, **kwargs)`: the vCard of
/// one partner (`text/vcard`), or a zip of them (`application/zip`).
async fn download_vcard(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let env = req.env()?;
    // Python kwargs: `partner_ids` is the comma-separated query parameter,
    // `partner` the record bound by the `<model("res.partner")>` converter —
    // the port receives the database id and browses it here.
    let partner_ids = params.opt_string("partner_ids")?;
    let partner_value = params.get("partner").cloned().unwrap_or(null);

    // Python: `if importlib.util.find_spec('vobject') is None: raise
    //     UserError(self.env._('vobject library is not installed'))` — a check
    // of the Python import machinery; the vCard serialization lives in
    // `res.partner._get_vcard_file`, which owns its own needs (dropped, see
    // the status file).

    let mut partners: Option<Records> = None;
    let mut partners_defined = false;
    if partner_ids.as_deref().is_some_and(|ids| !ids.is_empty()) {
        // Python: `list(filter(None, (int(pid) for pid in partner_ids.split(',')
        //     if pid.isdigit())))` — the falsy ids (0) are dropped too.
        let ids: Vec<i64> = partner_ids
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .filter(|pid| !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()))
            .filter_map(|pid| pid.parse::<i64>().ok())
            .filter(|id| *id != 0)
            .collect();
        let browsed = env.model("res.partner").browse(ids);
        partners_defined = true;
        if browsed.len() > 1 {
            // Python: `with io.BytesIO() as buffer: with zipfile.ZipFile(buffer, 'w')
            //     as zipf:` — one `Contacts.zip` carrying the vCard of every
            // partner (the default compression of the Python ZipFile is
            // ZIP_STORED).
            let mut buffer = std::io::Cursor::new(Vec::new());
            {
                let mut zipf = zip::ZipWriter::new(&mut buffer);
                let options = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored);
                for partner in browsed.iter() {
                    // filename = f"{partner.name or partner.email}.vcf"
                    let name = partner.get("name").await?;
                    let email = partner.get("email").await?;
                    let filename =
                        format!("{}.vcf", if name.is_truthy() { name } else { email }.to_string());
                    let content = ret_value(partner.call("_get_vcard_file", &[], &Object::new()).await?);
                    let data: Vec<u8> = match &content {
                        Value::Binary(bytes) => bytes.clone(),
                        other => other.to_string().into_bytes(),
                    };
                    zipf
                        .start_file(filename.as_str(), options)
                        .map_err(|e| OdooError::internal(format!("zip error: {e}")))?;
                    std::io::Write::write_all(&mut zipf, &data)
                        .map_err(|e| OdooError::internal(format!("zip write error: {e}")))?;
                }
                zipf.finish()
                    .map_err(|e| OdooError::internal(format!("zip error: {e}")))?;
            }
            // return request.make_response(buffer.getvalue(), [
            //     ('Content-Type', 'application/zip'),
            //     ('Content-Length', len(content)),  -- the last `content`, a
            //         Python quirk; the port carries the archive length
            //     ('Content-Disposition', content_disposition('Contacts.zip'))])
            let body = buffer.into_inner();
            let length = body.len().to_string();
            let disposition = content_disposition("Contacts.zip", "attachment")?;
            return response_with_headers(
                body,
                &[
                    ("Content-Type", "application/zip"),
                    ("Content-Length", length.as_str()),
                    ("Content-Disposition", disposition.as_str()),
                ],
            );
        }
        partners = Some(browsed);
    }

    // Python: `if partner or partners:` — `partners` is only defined when
    // `partner_ids` was given; when neither the path record nor `partner_ids`
    // is set and `partner` is falsy, Python raises an UnboundLocalError (a
    // server error), which the port reproduces.
    let single: Option<Records> = if partner_value.is_truthy() {
        let id = Id::from_value(&partner_value)?;
        Some(env.model("res.partner").browse(vec![id]))
    } else if partners_defined {
        partners.filter(|partners| !partners.is_empty())
    } else {
        return Err(OdooError::internal(
            "cannot access local variable 'partners' where it is not associated with a value",
        ));
    };

    if let Some(partner) = single {
        // Python: `content = partner._get_vcard_file()`
        let content = ret_value(partner.call("_get_vcard_file", &[], &Object::new()).await?);
        // Python: `filename = f"{partner.name or partner.email}.vcf"`
        let name = partner.get("name").await?;
        let email = partner.get("email").await?;
        let filename = format!("{}.vcf", if name.is_truthy() { name } else { email }.to_string());
        let body: Vec<u8> = match &content {
            Value::Binary(bytes) => bytes.clone(),
            other => other.to_string().into_bytes(),
        };
        let length = body.len().to_string();
        let disposition = content_disposition(&filename, "attachment")?;
        return response_with_headers(
            body,
            &[
                ("Content-Type", "text/vcard"),
                ("Content-Length", length.as_str()),
                ("Content-Disposition", disposition.as_str()),
            ],
        );
    }

    // Python: `return request.not_found()`
    Err(req.not_found(None))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The id parsing of `partner_ids`:
    /// `list(filter(None, (int(pid) for pid in partner_ids.split(',') if pid.isdigit())))`.
    #[test]
    fn test_partner_ids_parsing() {
        let parse = |partner_ids: &str| -> Vec<i64> {
            partner_ids
                .split(',')
                .filter(|pid| !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()))
                .filter_map(|pid| pid.parse::<i64>().ok())
                .filter(|id| *id != 0)
                .collect()
        };
        assert_eq!(parse("1,2,3"), vec![1, 2, 3]);
        // non digits are dropped
        assert_eq!(parse("1,abc,3"), vec![1, 3]);
        // `filter(None, ...)`: the 0 ids are dropped
        assert_eq!(parse("0,2"), vec![2]);
        // an empty segment is not a digit
        assert_eq!(parse("1,,3"), vec![1, 3]);
        assert!(parse("").is_empty());
    }

    /// The filename rule of the single-partner response:
    /// `f"{partner.name or partner.email}.vcf"`.
    #[test]
    fn test_vcard_filename() {
        let filename = |name: Value, email: Value| {
            format!("{}.vcf", if name.is_truthy() { name } else { email }.to_string())
        };
        assert_eq!(filename(Value::from("John"), Value::from("j@x.io")), "John.vcf");
        // an empty name falls back to the email
        assert_eq!(filename(Value::from(""), Value::from("j@x.io")), "j@x.io.vcf");
        assert_eq!(filename(Value::Bool(false), Value::from("j@x.io")), "j@x.io.vcf");
    }
}
