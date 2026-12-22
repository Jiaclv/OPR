//! Port of `odoo/addons/account/models/mail_template.py` (unit
//! account-mdl-decimal_precision): the `MailTemplate` extension guarding the
//! master mail templates of the invoice sending flow.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class MailTemplate(models.Model)` (mail_template.py:5):
/// `_inherit = 'mail.template'`.
pub struct MailTemplate;

impl ModelDef for MailTemplate {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["mail.template"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_master_mail_template", unlink_except_master_mail_template).ondelete(false),
        ]
    }
}

/// The master xml ids `unlink_except_master_mail_template` guards
/// (mail_template.py:10).
const MASTER_XMLIDS: [&str; 2] =
    ["account.email_template_edi_invoice", "account.email_template_edi_credit_note"];

odoo_orm::method! {
    /// `_unlink_except_master_mail_template(self)` (mail_template.py:9),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn unlink_except_master_mail_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `removed_xml_ids = set(self.get_external_id().values())`
        let removed_xml_ids: std::collections::HashSet<String> =
            recs.get_external_id().await?.into_iter().map(|(_id, xmlid)| xmlid).collect();
        // `if removed_xml_ids.intersection(master_xmlids):`
        if MASTER_XMLIDS.iter().any(|xmlid| removed_xml_ids.contains(*xmlid)) {
            return Err(OdooError::user(
                "You cannot delete this mail template, it is used in the invoice sending flow.",
            ));
        }
        Ok(Ret::None)
    }
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailTemplate)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_methods_and_master_xmlids() {
        let def = MailTemplate;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["mail.template".to_string()]);
        assert!(def.fields().is_empty());
        let methods = def.methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].name, "_unlink_except_master_mail_template");
        assert_eq!(methods[0].flags.ondelete.map(|flag| flag.at_uninstall), Some(false));
        // the master xml ids, in the order of the Python set literal
        assert_eq!(MASTER_XMLIDS.len(), 2);
        assert_eq!(MASTER_XMLIDS[0], "account.email_template_edi_invoice");
        assert_eq!(MASTER_XMLIDS[1], "account.email_template_edi_credit_note");
    }
}
