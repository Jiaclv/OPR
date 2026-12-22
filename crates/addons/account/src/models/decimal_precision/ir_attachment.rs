//! Port of `odoo/addons/account/models/ir_attachment.py` (unit
//! account-mdl-decimal_precision): the `IrAttachment` extension protecting the
//! attachments of companies with a restricted audit trail, and the zip of a
//! batch of attachments.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `class IrAttachment(models.Model)` (ir_attachment.py:9):
/// `_inherit = 'ir.attachment'`.
pub struct IrAttachment;

impl ModelDef for IrAttachment {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.attachment"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_build_zip_from_attachments", build_zip_from_attachments),
            // @api.ondelete(at_uninstall=True)
            Method::new("_except_audit_trail", except_audit_trail).ondelete(true),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("_post_add_create", post_add_create),
        ]
    }
}

/// The message of the restricted-audit-trail `UserError`. Python carries the
/// marker `ue._audit_trail = True` on the exception object; the port keys the
/// marker on this exact message — `_except_audit_trail` is its only raiser,
/// and the `write` override below is its only checker.
const AUDIT_TRAIL_MESSAGE: &str = "You cannot remove parts of a restricted audit trail.";

/// The restricted-audit-trail `UserError` (the Python `ue._audit_trail = True`).
fn audit_trail_error() -> OdooError {
    OdooError::user(AUDIT_TRAIL_MESSAGE)
}

/// `hasattr(e, '_audit_trail')`: whether the error is the marker error above.
fn is_audit_trail_error(error: &OdooError) -> bool {
    error.to_string().contains(AUDIT_TRAIL_MESSAGE)
}

/// The `Value` of a call that must carry one (`Ret::None` reads as the falsy
/// `False`).
fn call_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

odoo_orm::method! {
    /// `_build_zip_from_attachments(self)` (ir_attachment.py:12): the zip bytes
    /// resulting from compressing the attachments in `self`.
    async fn build_zip_from_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `buffer = io.BytesIO()`; `zipfile.ZipFile(buffer, 'w',
        // compression=zipfile.ZIP_DEFLATED)`
        let buffer = std::io::Cursor::new(Vec::new());
        let mut zipfile_obj = zip::ZipWriter::new(buffer);
        for attachment in recs.iter() {
            // `zipfile_obj.writestr(attachment.display_name, attachment.raw.content)`
            let display_name = attachment.get("display_name").await?.to_string();
            let content = match attachment.get("raw").await? {
                Value::Binary(bytes) => bytes,
                other => {
                    // Python: `attachment.raw` is `False` without a file, and
                    // `.content` on it raises AttributeError
                    return Err(OdooError::internal(format!(
                        "'bool' object has no attribute 'content' (the attachment {display_name:?} has no raw content): {other}"
                    )));
                }
            };
            let options =
                zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zipfile_obj
                .start_file(display_name, options)
                .map_err(|error| OdooError::internal(format!("zip error: {error}")))?;
            std::io::Write::write_all(&mut zipfile_obj, &content)
                .map_err(|error| OdooError::internal(format!("zip error: {error}")))?;
        }
        // `return buffer.getvalue()`
        let bytes = zipfile_obj
            .finish()
            .map_err(|error| OdooError::internal(format!("zip error: {error}")))?
            .into_inner();
        Ok(Ret::Value(Value::binary(bytes)))
    }
}

odoo_orm::method! {
    /// `_except_audit_trail(self)` (ir_attachment.py:21),
    /// `@api.ondelete(at_uninstall=True)`: forbid removing parts of a
    /// restricted audit trail.
    async fn except_audit_trail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `audit_trail_attachments = self.filtered(lambda attachment: ...)`
        let audit_trail_attachments = recs
            .filtered(|attachment| {
                Box::pin(async move {
                    // `attachment.raw.mimetype` — Python reads the mimetype off
                    // the lazily-loaded binary wrapper; the port reads the
                    // attachment's `mimetype` field
                    let mimetype = attachment.get("mimetype").await?.to_string();
                    Ok(attachment.get("res_model").await?.to_string() == "account.move"
                        && attachment.get("res_id").await?.is_truthy()
                        && attachment.get("raw").await?.is_truthy()
                        && attachment
                            .recs("company_id")
                            .await?
                            .get("restrictive_audit_trail")
                            .await?
                            .is_truthy()
                        && (mimetype == "application/pdf" || mimetype == "application/xml"))
                })
            })
            .await?;
        // `id2move = self.env['account.move'].browse(set(
        //     audit_trail_attachments.mapped('res_id'))).exists().grouped('id')`
        let res_ids: Vec<i64> = audit_trail_attachments
            .mapped("res_id")
            .await?
            .iter()
            .filter_map(Value::as_i64)
            .collect::<Vec<_>>();
        let unique_res_ids: Vec<i64> = {
            let mut seen = std::collections::HashSet::new();
            res_ids.into_iter().filter(|id| seen.insert(*id)).collect()
        };
        let id2move = recs
            .model("account.move")
            .browse(unique_res_ids)
            .exists()
            .await?
            .grouped_field("id")
            .await?;
        for attachment in audit_trail_attachments.iter() {
            // `move = id2move.get(attachment.res_id)`
            let res_id = attachment.get("res_id").await?;
            let grouped_move = id2move.get(&res_id.to_json().to_string()).map(|(_, records)| records.clone());
            // `if move and move.posted_before and move.company_id.restrictive_audit_trail:`
            if let Some(move_) = grouped_move {
                if move_.get("posted_before").await?.is_truthy()
                    && move_
                        .recs("company_id")
                        .await?
                        .get("restrictive_audit_trail")
                        .await?
                        .is_truthy()
                {
                    // `ue = UserError(...); ue._audit_trail = True; raise ue`
                    return Err(audit_trail_error());
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (ir_attachment.py:40): re-run the audit-trail guard
    /// when a watched field changes; the versioning through a `documents`
    /// document is allowed to detach the attachment.
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p
            .get::<Value>("vals", Value::Null)?
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("write() expects a dict of values"))?;
        p.done()?;

        // `if vals.keys() & {'res_id', 'res_model', 'raw', 'store_fname', 'db_datas', 'company_id'}:`
        const WATCHED: [&str; 6] = ["res_id", "res_model", "raw", "store_fname", "db_datas", "company_id"];
        if WATCHED.iter().any(|key| vals.contains_key(*key)) {
            // `try: self._except_audit_trail() except UserError as e:`
            if let Err(error) = recs.call("_except_audit_trail", &[], &Object::new()).await {
                let is_versioning_through_document = vals
                    .get("res_model")
                    .map(Value::to_string)
                    .as_deref()
                    == Some("documents.document")
                    && !["raw", "store_fname", "db_datas"].iter().any(|key| vals.contains_key(*key));
                // `raise  # do not raise if trying to version the attachment
                //         #  through a document`
                if !error.is_user_error() || !is_audit_trail_error(&error) || !is_versioning_through_document {
                    return Err(error);
                }
                vals.shift_remove("res_model");
                vals.shift_remove("res_id");
                // `super().write(vals)` — with the values the guard allowed
                return cx.call_super(recs, &[Value::Object(vals)], &Object::new()).await;
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `unlink(self)` (ir_attachment.py:55): the invoice pdf/xml attachments of
    /// companies with a restricted audit trail are detached from their field
    /// instead of deleted, and renamed.
    async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `invoice_pdf_attachments = self.filtered(lambda attachment: ...)`
        let invoice_pdf_attachments = recs
            .filtered(|attachment| {
                Box::pin(async move {
                    let res_field = attachment.get("res_field").await?.to_string();
                    Ok(attachment.get("res_model").await?.to_string() == "account.move"
                        && attachment.get("res_id").await?.is_truthy()
                        && (res_field == "invoice_pdf_report_file" || res_field == "ubl_cii_xml_file")
                        && attachment
                            .recs("company_id")
                            .await?
                            .get("restrictive_audit_trail")
                            .await?
                            .is_truthy())
                })
            })
            .await?;
        if !invoice_pdf_attachments.is_empty() {
            // only detach the document from the field, but keep it in the
            // database for the audit trail: `res_field = False`
            invoice_pdf_attachments.set("res_field", v!(false)).await?;
            // `today = format_date(self.env, fields.Date.context_today(self))`
            let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
            let today = odoo_orm::lang::format_date(recs, &Value::Date(today), None, None).await?;
            let user_name = recs.env().user().get("name").await?.to_string();
            for attachment in invoice_pdf_attachments.iter() {
                let name = attachment.get("name").await?.to_string();
                // `dot_index = attachment_name.rfind('.')`
                let (attachment_name, attachment_extension) = match name.rfind('.') {
                    // Python: `if dot_index > 0` (a leading dot is not an
                    // extension)
                    Some(dot_index) if dot_index > 0 => {
                        (name[..dot_index].to_string(), name[dot_index..].to_string())
                    }
                    _ => (name.clone(), String::new()),
                };
                // `attachment.name = _('%(attachment_name)s (detached by %(user)s
                //                     on %(date)s)%(attachment_extension)s', ...)`
                attachment
                    .set(
                        "name",
                        Value::from(format!(
                            "{attachment_name} (detached by {user_name} on {today}){attachment_extension}"
                        )),
                    )
                    .await?;
            }
        }
        // `super(IrAttachment, self - invoice_pdf_attachments).unlink()`
        cx.call_super(&recs.difference(&invoice_pdf_attachments)?, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_post_add_create(self, **kwargs)` (ir_attachment.py:83): feed the
    /// account move with the files it can import from the new attachments.
    async fn post_add_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).remaining();
        // `self.filtered(lambda attachment: attachment.res_model == 'account.move')`
        let move_attachments = recs
            .filtered(|attachment| {
                Box::pin(async move { Ok(attachment.get("res_model").await?.to_string() == "account.move") })
            })
            .await?;
        // `...grouped('res_id').items()`
        let grouped = move_attachments.grouped_field("res_id").await?;
        for (_key, (res_id, attachments)) in grouped {
            // `move = self.env['account.move'].browse(move_id)`
            let move_ = recs.model("account.move").browse(match &res_id {
                Value::Int(id) => vec![Id::Db(*id)],
                items @ (Value::Array(_) | Value::Tuple(_)) => {
                    items.as_slice().map_or_else(Vec::new, |items| {
                        items.iter().filter_map(|v| v.as_i64().map(Id::Db)).collect()
                    })
                }
                _ => Vec::new(),
            });
            // `files_data = move._to_files_data(attachments)`
            let mut files_data = call_value(
                move_.call("_to_files_data", &[rec_ids_value_or_false(&attachments)?], &Object::new()).await?,
                "account.move._to_files_data",
            )?;
            // `files_data.extend(move._unwrap_attachments(files_data))`
            let unwrapped = call_value(
                move_.call("_unwrap_attachments", &[files_data.clone()], &Object::new()).await?,
                "account.move._unwrap_attachments",
            )?;
            let mut items = files_data.as_slice().map_or_else(Vec::new, <[Value]>::to_vec);
            items.extend(unwrapped.as_slice().map_or_else(Vec::new, <[Value]>::to_vec));
            files_data = Value::from_vec(items);
            // `move._extend_with_attachments(files_data)`
            move_.call("_extend_with_attachments", &[files_data], &Object::new()).await?;
        }
        // `super()._post_add_create(**kwargs)`
        cx.call_super(recs, args, kwargs).await
    }
}

/// The ids of a recordset as a dynamic-call argument; an empty recordset is
/// `False`, like a falsy Python recordset.
fn rec_ids_value_or_false(recs: &Records) -> OdooResult<Value> {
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

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrAttachment)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn test_meta_methods_and_the_audit_trail_marker() {
        let def = IrAttachment;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.attachment".to_string()]);
        assert!(def.fields().is_empty());
        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_build_zip_from_attachments",
                "_except_audit_trail",
                "write",
                "unlink",
                "_post_add_create",
            ]
        );
        // @api.ondelete(at_uninstall=True)
        let ondelete = methods
            .iter()
            .find(|m| m.name == "_except_audit_trail")
            .map(|m| m.flags.ondelete.map(|flag| flag.at_uninstall))
            .flatten();
        assert_eq!(ondelete, Some(true));
        // the marker error carries the exact message `write` looks for
        let error = audit_trail_error();
        assert!(error.is_user_error());
        assert!(is_audit_trail_error(&error));
        // a plain user error is not the marker error
        assert!(!is_audit_trail_error(&OdooError::user("another problem")));
    }

    #[test]
    fn test_watched_keys_of_write() {
        // `vals.keys() & {'res_id', 'res_model', 'raw', 'store_fname', 'db_datas', 'company_id'}`
        const WATCHED: [&str; 6] = ["res_id", "res_model", "raw", "store_fname", "db_datas", "company_id"];
        let vals = vals! {"name": "x", "res_model": "account.move"};
        assert!(WATCHED.iter().any(|key| vals.contains_key(*key)));
        let vals = vals! {"name": "x", "mimetype": "application/pdf"};
        assert!(!WATCHED.iter().any(|key| vals.contains_key(*key)));
        // the versioning-through-document carve-out: `res_model` alone, none of
        // raw/store_fname/db_datas
        let vals = vals! {"res_model": "documents.document", "res_id": 3};
        let is_versioning = vals.get("res_model").map(Value::to_string).as_deref() == Some("documents.document")
            && !["raw", "store_fname", "db_datas"].iter().any(|key| vals.contains_key(*key));
        assert!(is_versioning);
        let vals = vals! {"res_model": "documents.document", "raw": Value::binary(b"x".to_vec())};
        let is_versioning = vals.get("res_model").map(Value::to_string).as_deref() == Some("documents.document")
            && !["raw", "store_fname", "db_datas"].iter().any(|key| vals.contains_key(*key));
        assert!(!is_versioning);
    }

    #[test]
    fn test_detached_name_format() {
        // the rename of `unlink`: '%(attachment_name)s (detached by %(user)s on
        // %(date)s)%(attachment_extension)s'
        let format_name = |name: &str| match name.rfind('.') {
            Some(dot_index) if dot_index > 0 => {
                let attachment_name = &name[..dot_index];
                let attachment_extension = &name[dot_index..];
                format!("{attachment_name} (detached by Mitchell Admin on 12/22/2026){attachment_extension}")
            }
            _ => format!("{name} (detached by Mitchell Admin on 12/22/2026)"),
        };
        assert_eq!(format_name("invoice.pdf"), "invoice (detached by Mitchell Admin on 12/22/2026).pdf");
        assert_eq!(format_name("bill.xml"), "bill (detached by Mitchell Admin on 12/22/2026).xml");
        // no dot / a leading dot: no extension split
        assert_eq!(format_name("noname"), "noname (detached by Mitchell Admin on 12/22/2026)");
        assert_eq!(format_name(".hidden"), ".hidden (detached by Mitchell Admin on 12/22/2026)");
    }

    /// The zip of two attachments, read back entry by entry
    /// (`zipfile.ZipFile(buffer, 'w', ZIP_DEFLATED)` +
    /// `writestr(attachment.display_name, attachment.raw.content)`).
    #[tokio::test]
    async fn test_build_zip_from_attachments_round_trips() {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::{MethodChain, ModelClass};
        use odoo_orm::registry::Registry;

        // a registry with `ir.attachment` (the fields the method reads) and
        // the account override installed
        let mut registry = Registry::init("test_db_zip", Vec::new());
        let mut class = ModelClass::new("ir.attachment", ModelMeta::new("ir.attachment"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        class.fields.insert("display_name".into(), FieldDef::char("display_name"));
        class.fields.insert("raw".into(), FieldDef::binary("raw"));
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        chains
            .entry("_build_zip_from_attachments".to_string())
            .or_default()
            .insert(0, Method::new("_build_zip_from_attachments", build_zip_from_attachments));
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("ir.attachment", Arc::new(class));
        let env = Environment::null_cursor(Arc::new(registry));

        // two seeded attachments: `bill_1.pdf` (a fake pdf header) and
        // `bill_2.xml` (some markup)
        let recs = env
            .model("ir.attachment")
            .browse(vec![Id::Db(1), Id::Db(2)]);
        recs.browse(vec![Id::Db(1)])
            .update_cache(vals! {"display_name": "bill_1.pdf", "raw": Value::binary(b"%PDF-1.4 bill".to_vec())}, false)
            .await
            .expect("seed attachment 1");
        recs.browse(vec![Id::Db(2)])
            .update_cache(vals! {"display_name": "bill_2.xml", "raw": Value::binary(b"<invoice/>".to_vec())}, false)
            .await
            .expect("seed attachment 2");

        let bytes = call_value(
            recs.call("_build_zip_from_attachments", &[], &Object::new()).await.unwrap(),
            "_build_zip_from_attachments",
        )
        .unwrap();
        let bytes = match bytes {
            Value::Binary(bytes) => bytes,
            other => panic!("expected bytes, got {other}"),
        };

        // the archive carries the two attachments, deflated, with their
        // display names as entry names and the raw bytes as contents
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a valid zip");
        assert_eq!(archive.len(), 2);
        let mut names = archive.file_names().map(str::to_string).collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, vec!["bill_1.pdf".to_string(), "bill_2.xml".to_string()]);
        let mut read_entry = |name: &str| -> Vec<u8> {
            let mut file = archive.by_name(name).expect("the entry");
            let mut content = Vec::new();
            std::io::Read::read_to_end(&mut file, &mut content).expect("read the entry");
            content
        };
        assert_eq!(read_entry("bill_1.pdf"), b"%PDF-1.4 bill".to_vec());
        assert_eq!(read_entry("bill_2.xml"), b"<invoice/>".to_vec());
    }
}
