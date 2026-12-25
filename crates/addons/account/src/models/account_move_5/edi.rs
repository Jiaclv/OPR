//! The EDI / document-import methods of `account.move`
//! (`odoo/addons/account/models/account_move.py` lines 5037-5157): the
//! import-source attachment bookkeeping, the attachment extension hook and
//! the small EDI helpers.

use std::future::Future;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_recs, call_value, ids_of_value, rec_ids_value, LOGGER_NAME};

method! {
    /// `_get_import_source_attachment(self, selected_file_data)` —
    /// `@api.model` (account_move.py:5042): return the attachment to keep as
    /// source for reloading imported data. The selected file may be an
    /// embedded file without its own attachment record. In that case, keep
    /// the origin attachment so it can be unwrapped again when reloading.
    pub async fn _get_import_source_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let selected_file_data: Object = p.get("selected_file_data", Object::new())?;
        p.done()?;
        // return selected_file_data.get('attachment') or
        //        selected_file_data.get('origin_attachment')
        let attachment = selected_file_data
            .get("attachment")
            .cloned()
            .unwrap_or(Value::Bool(false));
        let origin_attachment = selected_file_data
            .get("origin_attachment")
            .cloned()
            .unwrap_or(Value::Bool(false));
        Ok(Ret::Value(if attachment.is_truthy() { attachment } else { origin_attachment }))
    }
}

method! {
    /// `_should_store_import_source_attachment(self, selected_file_data)`
    /// (account_move.py:5053): hook to decide whether the import source
    /// attachment should be stored. Modules can override this to opt out of
    /// generic reload behavior.
    pub async fn _should_store_import_source_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _selected_file_data: Value = p.opt("selected_file_data")?.unwrap_or(Value::Bool(false));
        p.done()?;
        Ok(Ret::Value(Value::Bool(true)))
    }
}

method! {
    /// `_set_import_source_attachment(self, file_data_group, new=False)`
    /// (account_move.py:5063).
    pub async fn _set_import_source_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let file_data_group: Value = p.get("file_data_group", Value::Bool(false))?;
        let new: bool = p.get("new", false)?;
        p.done()?;
        recs.ensure_one()?;
        let selected_file_data = call_value(
            recs
                .call("_get_selected_import_file_data", &[file_data_group], &vals! {"new": new})
                .await?,
        );
        let should_store = call_value(
            recs
                .call("_should_store_import_source_attachment", &[selected_file_data.clone()], &Object::new())
                .await?,
        );
        if should_store.is_truthy() {
            let attachment = call_value(
                recs.call("_get_import_source_attachment", &[selected_file_data], &Object::new()).await?,
            );
            // self.import_source_attachment_id = <attachment record> — the
            // port assigns the attachment ids (contract §14)
            let ids = ids_of_value(&attachment);
            recs.set(
                "import_source_attachment_id",
                Value::from_vec(ids.iter().map(Id::to_value).collect::<Vec<_>>()),
            )
            .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_extend_with_attachments(self, files_data, new=False)`
    /// (account_move.py:5069): extends `account.document.import.mixin`'s
    /// version with the import-source attachment and the bill-to-purchase-
    /// order link.
    pub async fn _extend_with_attachments(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let files_data: Value = p.get("files_data", Value::Bool(false))?;
        let new: bool = p.get("new", false)?;
        p.done()?;
        if new {
            // we force an early access token write to prevent edge-cases where
            // the notification email will fail because the OCR/IAP (async)
            // callback triggers a concurrent update on the same account move
            recs.call("_portal_ensure_token", &[], &Object::new()).await?;
            recs.flush_recordset(Some(&["access_token"])).await?;
        }
        let existing_lines = recs.recs("invoice_line_ids").await?;
        // res = super()._extend_with_attachments(files_data, new)
        let super_res = cx
            .call_super(recs, &[files_data.clone(), Value::from(new)], &Object::new())
            .await?;
        let res = match &super_res {
            Ret::Value(value) => value.clone(),
            Ret::None => Value::Bool(false),
            Ret::Records(records) => rec_ids_value(records)?,
        };

        if res.is_truthy() {
            recs
                .call("_set_import_source_attachment", &[files_data.clone()], &vals! {"new": new})
                .await?;
        }

        let new_lines = recs.recs("invoice_line_ids").await?.difference(&existing_lines)?;
        if !new_lines.is_empty() {
            new_lines.set("is_imported", Value::Bool(true)).await?;
            if existing_lines.is_empty() {
                let origin_from_description = files_data
                    .as_slice()
                    .map(|items| {
                        items
                            .iter()
                            .any(|file_data| file_data.get("invoice_origin_from_description").map_or(false, Value::is_truthy))
                    })
                    .unwrap_or(false);
                // except (UserError, ValueError): log and continue
                let linked = recs
                    .with_context(vals! {
                        "default_move_type": recs.get("move_type").await?,
                        "invoice_origin_from_description": origin_from_description,
                    })
                    .call("_link_bill_origin_to_purchase_orders", &[], &vals! {"timeout": 4})
                    .await;
                if let Err(error) = linked {
                    // Python catches UserError and ValueError here
                    if error.is_user_error() || matches!(error, OdooError::Internal(_)) {
                        odoo::logging::Logger::new(LOGGER_NAME)
                            .error("Failed to link bill to purchase order");
                    } else {
                        return Err(error);
                    }
                }
            }
        }

        if new {
            // attachments = set(self.attachment_ids +
            //                   self._from_files_data(files_data +
            //                                         self._unwrap_attachments(files_data)))
            let unwrapped = call_value(recs.call("_unwrap_attachments", &[files_data.clone()], &Object::new()).await?);
            let combined_files = concat_values(&files_data, &unwrapped)?;
            let from_files = call_recs(
                recs.call("_from_files_data", &[combined_files], &Object::new()).await?,
                &recs.model("ir.attachment"),
            );
            let attachment_ids = recs.recs("attachment_ids").await?;
            let attachments = attachment_ids.union_one(&from_files)?;
            // mail_params = {'attachment_ids': [Command.create({...}) for
            //                 attachment in attachments]}
            let mut attachment_commands = Vec::new();
            for attachment_record in attachments.iter() {
                let name = attachment_record.get("name").await?.to_string();
                let mimetype = attachment_record.get("mimetype").await?.to_string();
                let raw = attachment_record.get("raw").await?;
                attachment_commands.push(Value::from_vec(vec![
                    Value::Int(Command::Create.code()),
                    v!(0),
                    v!({"name": format!("MAIL_{name}"), "mimetype": mimetype, "raw": raw}),
                ]));
            }
            // except Exception: log and continue
            let notified = recs
                .recs("journal_id")
                .await?
                .call(
                    "_notify_invoice_subscribers",
                    &[],
                    &vals! {
                        "invoice": rec_ids_value(recs)?,
                        "mail_params": v!({"attachment_ids": attachment_commands}),
                    },
                )
                .await;
            if let Err(error) = notified {
                odoo::logging::Logger::new(LOGGER_NAME)
                    .error(format!("Failed to notify invoice subscribers after EDI import.: {error}"));
            }
        }

        recs.call("_post_process_link_to_purchase_order", &[rec_ids_value(recs)?], &Object::new())
            .await?;

        Ok(super_res)
    }
}

method! {
    /// `_create_records_from_attachments_default_create_values(self)`
    /// (account_move.py:5116): the default for the tax mode for all imported
    /// invoices should be tax excluded.
    pub async fn _create_records_from_attachments_default_create_values(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let values = call_value(cx.call_super(recs, args, kwargs).await?);
        let mut values = values
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("super()._create_records_from_attachments_default_create_values() must return a dict"))?;
        values.insert("document_tax_mode".to_string(), v!("tax_excluded"));
        Ok(Ret::Value(Value::Object(values)))
    }
}

method! {
    /// `_get_edi_creation(self)` — `@contextmanager` (account_move.py:5123):
    /// get an environment to import documents from other sources, allowing to
    /// edit the current move or create a new one, computing the dynamic lines
    /// only at the end.
    ///
    /// The caller's body cannot travel through a dynamic call (contract §13);
    /// the logic is [`edi_creation_impl`], which takes the body as a closure
    /// receiving the `move` the Python `yield` produces.
    pub async fn _get_edi_creation(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!(
            "TODO(port): account_move.py:5122 the @contextmanager body cannot travel \
             through a dynamic call (contract §13); use edi_creation_impl(recs, body)"
        )
    }
}

/// The body of `_get_edi_creation` (account_move.py:5123): run ``body(move)``
/// inside `_check_balanced(container)`, `_disable_discount_precision()` and
/// `_sync_dynamic_lines(container)`, where
/// `move = self or self.create({})` and `container['records'] = move` after
/// the body, before the exits.
pub(crate) async fn edi_creation_impl<T, F, Fut>(recs: &Records, body: F) -> OdooResult<T>
where
    F: FnOnce(Records) -> Fut,
    Fut: Future<Output = OdooResult<T>>,
{
    // container = {'records': self}
    let container: crate::models::account_move_4::SyncContainer =
        Arc::new(std::sync::Mutex::new(recs.clone()));
    // `with self._check_balanced(container):` — the outermost manager
    crate::models::account_move_3::checks::check_balanced_impl(
        recs,
        &container,
        // `with self._disable_discount_precision():`
        disable_discount_precision_impl(recs, || async {
            // `with self._sync_dynamic_lines(container):`
            //     move = self or self.create({})
            //     yield move
            //     container['records'] = move
            crate::models::account_move_4::sync_stack::sync_dynamic_lines_impl(
                recs,
                &container,
                async {
                    let move_recs = if recs.is_empty() {
                        // `self.create({})` — the single-dict form of
                        // `create()` (a `@api.model_create_multi` method)
                        let ret = recs.call("create", &[Value::Object(Object::new())], &Object::new()).await?;
                        match ret {
                            Ret::Records(records) => records,
                            _ => {
                                return Err(OdooError::internal(
                                    "account.move.create did not return a recordset",
                                ))
                            }
                        }
                    } else {
                        recs.clone()
                    };
                    let result = body(move_recs.clone()).await?;
                    // container['records'] = move
                    crate::models::account_move_4::set_container_records(&container, move_recs);
                    Ok(result)
                },
            )
            .await
        }),
    )
    .await
}

method! {
    /// `_disable_discount_precision(self)` — `@contextmanager`
    /// (account_move.py:5139): disable the user defined precision for
    /// discounts, useful for importing documents coming from other softwares
    /// and providers.
    ///
    /// The caller's body cannot travel through a dynamic call (contract §13);
    /// the logic is [`disable_discount_precision_impl`].
    pub async fn _disable_discount_precision(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!(
            "TODO(port): account_move.py:5138 the @contextmanager body cannot travel \
             through a dynamic call (contract §13); use disable_discount_precision_impl(recs, body)"
        )
    }
}

/// The body of `_disable_discount_precision` (account_move.py:5139): run
/// ``body`` inside the `_disable_recursion({'records': self},
/// 'ignore_discount_precision')` guard (the defaults apply: the context key
/// `ignore_discount_precision` is truthy inside the guard).
pub(crate) async fn disable_discount_precision_impl<T, F, Fut>(recs: &Records, body: F) -> OdooResult<T>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = OdooResult<T>>,
{
    crate::models::account_move_7::tooling::disable_recursion(
        recs,
        &Value::Null,
        "ignore_discount_precision",
        Value::Null,
        Value::Bool(true),
        |_disabled| body(),
    )
    .await
}

method! {
    /// `_reason_cannot_decode_has_invoice_lines(self)`
    /// (account_move.py:5149): helper to get a reason why an invoice cannot
    /// be decoded if it has invoice lines.
    pub async fn _reason_cannot_decode_has_invoice_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if !recs.recs("invoice_line_ids").await?.is_empty() {
            return Ok(Ret::Value(v!("The invoice already contains lines.")));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_post_process_link_to_purchase_order(self, invoice)` — `@api.model`
    /// (account_move.py:5155): to be implemented in modules needing to
    /// process the invoice after it was linked (or not) to a PO.
    pub async fn _post_process_link_to_purchase_order(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _invoice: Value = p.get("invoice", Value::Bool(false))?;
        p.done()?;
        Ok(Ret::None)
    }
}

/// `files_data + other`: the concatenation of two list values.
fn concat_values(first: &Value, second: &Value) -> OdooResult<Value> {
    let mut items = first.as_slice().map(|items| items.to_vec()).unwrap_or_default();
    if let Some(second) = second.as_slice() {
        items.extend(second.iter().cloned());
    }
    Ok(Value::from_vec(items))
}
