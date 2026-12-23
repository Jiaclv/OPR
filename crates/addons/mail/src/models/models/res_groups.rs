//! Port of `odoo/addons/mail/models/res_groups.py` (unit mail-mdl-models):
//! the `res.groups` extension of the mail addon.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class ResGroups(models.Model)` (res_groups.py:6), `_inherit = 'res.groups'`:
/// a pure extension of the groups model.
pub struct ResGroups;

impl ModelDef for ResGroups {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.groups"])
    }

    fn fields(&self) -> Vec<odoo_orm::fields::FieldDef> {
        // the class declares no field
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_light_group_xmlids", _get_light_group_xmlids)]
    }
}

method! {
    /// `_get_light_group_xmlids(self)` (res_groups.py:9): the xml ids of the
    /// groups the "light" user interface keeps (the mail inbox notification
    /// group is one of them).
    pub async fn _get_light_group_xmlids(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut xmlids = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
            Ret::None => Vec::new(),
            _ => {
                return Err(OdooError::internal(
                    "res.groups._get_light_group_xmlids did not return a value",
                ))
            }
        };
        // return (*super()._get_light_group_xmlids(), 'mail.group_mail_notification_type_inbox')
        xmlids.push(v!("mail.group_mail_notification_type_inbox"));
        Ok(Ret::Value(Value::from_vec(xmlids)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_extends_res_groups() {
        let def = ResGroups;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // `_inherit = 'res.groups'`, no `_name`
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.groups".to_string()]);
        // the class declares no field and one method
        assert!(def.fields().is_empty());
        let methods = ResGroups.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_get_light_group_xmlids"]);
    }
}
