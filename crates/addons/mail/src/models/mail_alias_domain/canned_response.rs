//! Port of `odoo/addons/mail/models/mail_canned_response.py` (unit
//! mail-mdl-mail_alias_domain): `MailCannedResponse` (`mail.canned.response`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class MailCannedResponse(models.Model)` (mail_canned_response.py:11):
/// canned response: content that automatically replaces shortcuts of your
/// choosing. This content can still be adapted before sending your message.
pub struct MailCannedResponse;

impl ModelDef for MailCannedResponse {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.canned.response") // _name
            .description("Canned Response") // _description
            .order("id desc") // _order
            .rec_name("source") // _rec_name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("source")
                .string("Shortcut")
                .required(true)
                .index(odoo_orm::fields::IndexSpec::Trigram)
                // Python: `copy=mark_as_copy('source')` — a callable `copy`
                // appending " (copy)" on duplication; `FieldDef.copy` is a
                // bool, the port falls back on the plain copy (see the status
                // file, Deviations).
                .copy(true)
                .help("Canned response that will automatically be substituted with longer content in your messages. Type '::' followed by the name of your shortcut (e.g. ::hello) to use in your messages."),
            FieldDef::text("substitution")
                .string("Substitution")
                .required(true)
                .help("Content that will automatically replace the shortcut of your choosing. This content can still be adapted before sending your message."),
            FieldDef::datetime("last_used")
                .string("Last Used")
                .help("Last time this canned_response was used"),
            // Python: `domain=lambda self: [("id", "in", self.env.user.all_group_ids.ids)]`,
            // `falsy_value_label=_lt("🔒 Private")` — a view-only label with
            // no `FieldDef` parameter (dropped, status file).
            FieldDef::many2many("group_ids", "res.groups", "", "", "")
                .string("Authorized Groups")
                .domain(DomainSpec::Callable(Arc::new(_domain_group_ids))),
            FieldDef::boolean("is_shared")
                .string("Determines if the canned_response is currently shared with other users")
                .compute("_compute_is_shared")
                .store(true),
            FieldDef::boolean("is_editable")
                .string("Determines if the canned response can be edited by the current user")
                .compute("_compute_is_editable"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends("group_ids")
            Method::new("_compute_is_shared", _compute_is_shared).depends(&["group_ids"]),
            // @api.depends_context('uid') @api.depends("create_uid")
            Method::new("_compute_is_editable", _compute_is_editable)
                .depends_context(&["uid"])
                .depends(&["create_uid"]),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("_broadcast", _broadcast),
            Method::new("_store_canned_response_fields", _store_canned_response_fields),
        ]
    }
}

odoo_orm::method! {
    /// The `domain=lambda self: [("id", "in", self.env.user.all_group_ids.ids)]`
    /// of `group_ids` — the callable domain form (`DomainSpec::Callable`).
    pub(crate) async fn _domain_group_ids(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python: `[("id", "in", self.env.user.all_group_ids.ids)]`
        let group_ids = recs.env().user().recs("all_group_ids").await?;
        let ids = group_ids.int_ids()?;
        Ok(Ret::Value(v!([v!(["id", "in", ids])])))
    }
}

method! {
    /// `_compute_is_shared(self)` (mail_canned_response.py:48),
    /// `@api.depends("group_ids")`.
    pub async fn _compute_is_shared(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for canned_response in recs.iter() {
            // Python: `canned_response.is_shared = bool(canned_response.group_ids)`
            let is_shared = !canned_response.recs("group_ids").await?.is_empty();
            canned_response.set("is_shared", Value::from(is_shared)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_editable(self)` (mail_canned_response.py:54),
    /// `@api.depends_context('uid')` `@api.depends("create_uid")`.
    pub async fn _compute_is_editable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `creating = self.filtered(lambda c: not c.id)`
        let creating = recs
            .filtered(|c| {
                Box::pin(async move {
                    // `not c.id`: an existing database id is truthy, a new id
                    // is falsy (NewId.__bool__)
                    Ok(!matches!(c.id(), Ok(id) if id.as_i64().is_some()))
                })
            })
            .await?;
        // Python: `updating = self - creating`
        let updating = recs.difference(&creating)?;
        // Python: `editable = creating._filtered_access("create") + updating._filtered_access("write")`
        let editable = creating.filtered_access("create").await?.concat_one(&updating.filtered_access("write").await?)?;
        for canned_response in editable.iter() {
            canned_response.set("is_editable", v!(true)).await?;
        }
        // Python: `(self - editable).is_editable = False`
        for canned_response in recs.difference(&editable)?.iter() {
            canned_response.set("is_editable", v!(false)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (mail_canned_response.py:62),
    /// `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // Python: `res = super().create(vals_list)`
        let res = match cx.call_super(recs, &[vals_list], &Object::new()).await? {
            Ret::Records(records) => records,
            _ => return Err(OdooError::internal("mail.canned.response.create: super() did not return a recordset")),
        };
        res.call("_broadcast", &[], &Object::new()).await?;
        Ok(Ret::Records(res))
    }
}

method! {
    /// `write(self, vals)` (mail_canned_response.py:67).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let res = cx.call_super(recs, args, kwargs).await?;
        recs.call("_broadcast", &[], &Object::new()).await?;
        Ok(res)
    }
}

method! {
    /// `unlink(self)` (mail_canned_response.py:72).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python: `self._broadcast(delete=True)`
        recs.call("_broadcast", &[], &vals! {"delete": true}).await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_broadcast(self, *, delete=False)` (mail_canned_response.py:76).
    pub async fn _broadcast(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let delete: bool = p.get("delete", false)?;
        p.done()?;
        let _ = (recs, delete);
        todo!("TODO(port): mail_canned_response.py:77 uses mail.tools.discuss.Store (discuss tools unit)")
    }
}

method! {
    /// `_store_canned_response_fields(self, res)` (mail_canned_response.py:89).
    pub async fn _store_canned_response_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): mail_canned_response.py:89 uses mail.tools.discuss.Store.FieldList (discuss tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::IndexSpec;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailCannedResponse;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.canned.response"));
        assert_eq!(meta.description.as_deref(), Some("Canned Response"));
        assert_eq!(meta.order.as_deref(), Some("id desc"));
        assert_eq!(meta.rec_name.as_deref(), Some("source"));
        assert!(!meta.abstract_);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailCannedResponse.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["source", "substitution", "last_used", "group_ids", "is_shared", "is_editable"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        let source = field("source");
        assert_eq!(source.ty, odoo_orm::fields::FieldType::Char);
        assert_eq!(source.string.as_deref(), Some("Shortcut"));
        assert_eq!(source.required, Some(true));
        assert_eq!(source.index, Some(IndexSpec::Trigram));
        assert_eq!(source.help.as_deref(), Some("Canned response that will automatically be substituted with longer content in your messages. Type '::' followed by the name of your shortcut (e.g. ::hello) to use in your messages."));
        let substitution = field("substitution");
        assert_eq!(substitution.ty, odoo_orm::fields::FieldType::Text);
        assert_eq!(substitution.required, Some(true));
        let last_used = field("last_used");
        assert_eq!(last_used.ty, odoo_orm::fields::FieldType::Datetime);
        assert_eq!(last_used.string.as_deref(), Some("Last Used"));
        let group_ids = field("group_ids");
        assert_eq!(group_ids.comodel(), Some("res.groups"));
        assert_eq!(group_ids.string.as_deref(), Some("Authorized Groups"));
        assert!(matches!(&group_ids.args, odoo_orm::fields::FieldArgs::Many2many { domain: DomainSpec::Callable(_), .. }));
        let is_shared = field("is_shared");
        assert!(matches!(&is_shared.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_is_shared"))));
        assert_eq!(is_shared.store, Some(true));
        let is_editable = field("is_editable");
        assert!(matches!(&is_editable.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_is_editable"))));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailCannedResponse.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_is_shared",
                "_compute_is_editable",
                "create",
                "write",
                "unlink",
                "_broadcast",
                "_store_canned_response_fields",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        let shared = method("_compute_is_shared");
        assert_eq!(shared.flags.depends, vec!["group_ids"]);
        let editable = method("_compute_is_editable");
        assert_eq!(editable.flags.depends, vec!["create_uid"]);
        assert_eq!(editable.flags.depends_context, vec!["uid"]);
        assert!(method("create").flags.create_multi);
    }
}
