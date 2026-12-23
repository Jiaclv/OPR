//! The data-attachments and controllers security helpers of `mail.thread`
//! (`mail_thread.py:5437-5487`): `_get_mail_thread_data_attachments`,
//! `_get_allowed_message_params`, `_get_allowed_access_params`,
//! `_get_thread_with_access`, `_get_customer_portal_message_types` and
//! `_get_share_message_domain`.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, ret_value};

method! {
    /// `_get_mail_thread_data_attachments(self)` (mail_thread.py:5437): the
    /// attachments of the thread, without the SVG originals (when the
    /// `original_id` field exists) and without the non-SVG rewrites.
    pub async fn _get_mail_thread_data_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let mut res = recs
            .env()
            .model("ir.attachment")
            .search(
                &v!([
                    v!(["res_id", "=", db_id(&recs.id()?)?]),
                    v!(["res_model", "=", recs.model_name()]),
                ]),
                0,
                None,
                Some("id desc"),
            )
            .await?;
        if recs.env().model("ir.attachment").contains_field("original_id") {
            // If the image is SVG: We take the png version if exist otherwise we
            // take the svg. If the image is not SVG: We take the original one
            // if exist otherwise we take it.
            let svg_ids = res
                .filtered(|attachment| {
                    Box::pin(async move { Ok(attachment.get("mimetype").await?.to_string() == "image/svg+xml") })
                })
                .await?;
            let non_svg_ids = res.difference(&svg_ids)?;
            let original_ids = res.mapped_recs("original_id").await?;
            let svg_ids_set: HashSet<Id> = svg_ids.ids().iter().cloned().collect();
            let non_svg_ids_set: HashSet<Id> = non_svg_ids.ids().iter().cloned().collect();
            let original_ids_set: HashSet<Id> = original_ids.ids().iter().cloned().collect();
            res = res
                .filtered(|attachment| {
                    let svg_ids_set = svg_ids_set.clone();
                    let non_svg_ids_set = non_svg_ids_set.clone();
                    let original_ids_set = original_ids_set.clone();
                    Box::pin(async move {
                        let in_svg = matches!(attachment.id(), Ok(id) if svg_ids_set.contains(&id));
                        let in_non_svg = matches!(attachment.id(), Ok(id) if non_svg_ids_set.contains(&id));
                        let original = attachment.recs("original_id").await?;
                        let original_in_non_svg = matches!(original.id(), Ok(id) if non_svg_ids_set.contains(&id));
                        // Python: `(attachment in svg_ids and attachment not in original_ids)
                        //          or (attachment in non_svg_ids and attachment.original_id not in non_svg_ids)`
                        Ok((in_svg && !matches!(attachment.id(), Ok(id) if original_ids_set.contains(&id)))
                            || (in_non_svg && !original_in_non_svg))
                    })
                })
                .await?;
        }
        Ok(Ret::Records(res))
    }
}

method! {
    /// `_get_allowed_message_params(self)` (mail_thread.py:5456): set of
    /// parameters that are forwarded without control to
    /// sudo().message_post() and sudo()._message_update_content(), which
    /// means these parameters should be either inoffensive or safely handled
    /// by these methods. Parameters requiring special processing need to be
    /// manually handled in _prepare_message_data.
    pub async fn _get_allowed_message_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!(["email_add_signature", "message_type", "subject", "subtype_xmlid"])))
    }
}

method! {
    /// `_get_allowed_access_params(self)` (mail_thread.py:5463), `@api.model`.
    pub async fn _get_allowed_access_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_get_thread_with_access(self, thread_id, *, mode="read", **kwargs)`
    /// (mail_thread.py:5467): the thread with ``thread_id`` when the current
    /// user may access it in ``mode``, the empty recordset otherwise.
    pub async fn _get_thread_with_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let thread_id: Value = p.get("thread_id", Value::Null)?;
        let mode: String = p.get("mode", "read".to_string())?;
        let (_rest_args, rest_kwargs) = p.remaining();
        p.done()?;
        // sanity check on kwargs
        let allowed_params = ret_value(
            recs.call("_get_allowed_access_params", &[], &Object::new()).await?,
            "_get_allowed_access_params",
        )?;
        let allowed: Vec<&str> = allowed_params.as_slice().map(|items| items.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        let invalid: Vec<&String> = rest_kwargs.keys().filter(|key| !allowed.contains(&key.as_str())).collect();
        if !invalid.is_empty() {
            log::warn!(
                target: "odoo.addons.mail.models.mail_thread",
                "Invalid access parameters to _get_thread_with_access: {}",
                invalid.iter().map(|key| Value::from(key.as_str()).py_repr()).collect::<Vec<_>>().join(", "),
            );
        }

        let thread = recs.browse(super::shared::db_ids_of_value(&thread_id));
        // Python: `if thread.exists() and thread.sudo(False).with_context(
        //          allowed_company_ids=[]).has_access(mode):`
        let mut accessible = !thread.exists().await?.is_empty();
        if accessible {
            accessible = thread
                .sudo(false)
                .with_context(vals! {"allowed_company_ids": v!([])})
                .has_access(&mode)
                .await?;
        }
        if accessible {
            return Ok(Ret::Records(thread));
        }
        Ok(Ret::Records(recs.browse(())))
    }
}

method! {
    /// `_get_customer_portal_message_types(self)` (mail_thread.py:5481):
    /// return a list of message types visible in a shared context. Override
    /// this method to customize visibility for specific models.
    pub async fn _get_customer_portal_message_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!(["auto_comment", "comment", "email", "email_outgoing"])))
    }
}

method! {
    /// `_get_share_message_domain(self)` (mail_thread.py:5486): the
    /// `SHARE_DOMAIN` of mail.message (mail_message.py:33).
    pub async fn _get_share_message_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(odoo_orm::method::Ret::Value(super::shared::domain_value(&super::shared::share_domain())))
    }
}
