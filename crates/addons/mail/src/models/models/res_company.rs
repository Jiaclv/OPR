//! Port of `odoo/addons/mail/models/res_company.py` (unit mail-mdl-models):
//! the `res.company` extension of the mail addon (the alias domain, the
//! bounce/catchall emails and the email button colors).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class ResCompany(models.Model)` (res_company.py:7), `_inherit =
/// 'res.company'`: a pure extension of the company model.
pub struct ResCompany;

impl ModelDef for ResCompany {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.company"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("alias_domain_id", "mail.alias.domain")
                .string("Email Domain")
                .index(IndexSpec::BTreeNotNull)
                .default("_default_alias_domain_id"),
            FieldDef::char("bounce_email").string("Bounce Email").compute("_compute_bounce"),
            FieldDef::char("bounce_formatted").string("Bounce").compute("_compute_bounce"),
            FieldDef::char("catchall_email").string("Catchall Email").compute("_compute_catchall"),
            FieldDef::char("catchall_formatted").string("Catchall").compute("_compute_catchall"),
            FieldDef::char("default_from_email")
                .string("Default From")
                .related("alias_domain_id.default_from_email")
                .readonly(true),
            // the compute method is sudo'ed because it needs to access res.partner records
            // portal users cannot access those (but they should be able to read the company email address)
            FieldDef::char("email_formatted")
                .string("Formatted Email")
                .compute("_compute_email_formatted")
                .compute_sudo(true),
            FieldDef::char("email_primary_color").string("Email Button Text").default(v!("#FFFFFF")).readonly(false),
            FieldDef::char("email_secondary_color").string("Email Button Color").default(v!("#875A7B")).readonly(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // default=lambda self: self._default_alias_domain_id()
            Method::new("_default_alias_domain_id", _default_alias_domain_id),
            // @api.depends('alias_domain_id', 'name')
            Method::new("_compute_bounce", _compute_bounce).depends(&["alias_domain_id", "name"]),
            // @api.depends('alias_domain_id', 'name')
            Method::new("_compute_catchall", _compute_catchall).depends(&["alias_domain_id", "name"]),
            // @api.depends('partner_id', 'catchall_formatted')
            Method::new("_compute_email_formatted", _compute_email_formatted)
                .depends(&["partner_id", "catchall_formatted"]),
        ]
    }
}

method! {
    /// `_default_alias_domain_id(self)` (res_company.py:10): the first alias
    /// domain, the default of `alias_domain_id`.
    pub async fn _default_alias_domain_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let domain = recs.model("mail.alias.domain").search(&v!([]), 0, Some(1), None).await?;
        Ok(Ret::Records(domain))
    }
}

method! {
    /// `_compute_bounce(self)` (res_company.py:36),
    /// `@api.depends('alias_domain_id', 'name')`.
    pub async fn _compute_bounce(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("bounce_email", "").await?;
        recs.set("bounce_formatted", "").await?;

        let with_alias = recs.filtered_field("alias_domain_id").await?;
        for company in with_alias.iter() {
            let bounce_email = company.recs("alias_domain_id").await?.get("bounce_email").await?;
            company.set("bounce_email", bounce_email.clone()).await?;
            let name = company.get("name").await?;
            let bounce_formatted =
                odoo_tools::mail::formataddr((&name.to_string(), &bounce_email.to_string()), "utf-8")?;
            company.set("bounce_formatted", bounce_formatted).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_catchall(self)` (res_company.py:46),
    /// `@api.depends('alias_domain_id', 'name')`.
    pub async fn _compute_catchall(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("catchall_email", "").await?;
        recs.set("catchall_formatted", "").await?;

        let with_alias = recs.filtered_field("alias_domain_id").await?;
        for company in with_alias.iter() {
            let catchall_email = company.recs("alias_domain_id").await?.sudo(true).get("catchall_email").await?;
            company.set("catchall_email", catchall_email.clone()).await?;
            let name = company.get("name").await?;
            let catchall_formatted =
                odoo_tools::mail::formataddr((&name.to_string(), &catchall_email.to_string()), "utf-8")?;
            company.set("catchall_formatted", catchall_formatted).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_email_formatted(self)` (res_company.py:56),
    /// `@api.depends('partner_id', 'catchall_formatted')`.
    pub async fn _compute_email_formatted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let partner_email_formatted = company.recs("partner_id").await?.get("email_formatted").await?;
            if partner_email_formatted.is_truthy() {
                company.set("email_formatted", partner_email_formatted).await?;
            } else {
                let catchall_formatted = company.get("catchall_formatted").await?;
                if catchall_formatted.is_truthy() {
                    company.set("email_formatted", catchall_formatted).await?;
                } else {
                    company.set("email_formatted", "").await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldArgs;

    #[test]
    fn test_meta_extends_res_company() {
        let def = ResCompany;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // `_inherit = 'res.company'`, no `_name`
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.company".to_string()]);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResCompany.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "alias_domain_id",
                "bounce_email",
                "bounce_formatted",
                "catchall_email",
                "catchall_formatted",
                "default_from_email",
                "email_formatted",
                "email_primary_color",
                "email_secondary_color",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // alias_domain_id: Many2one('mail.alias.domain', string='Email Domain',
        //     index='btree_not_null', default=...)
        let alias_domain_id = field("alias_domain_id");
        assert_eq!(alias_domain_id.comodel(), Some("mail.alias.domain"));
        assert_eq!(alias_domain_id.string.as_deref(), Some("Email Domain"));
        assert_eq!(alias_domain_id.index, Some(IndexSpec::BTreeNotNull));
        assert_eq!(alias_domain_id.default.as_ref().and_then(|d| d.as_name()), Some("_default_alias_domain_id"));
        // bounce_email / bounce_formatted share _compute_bounce
        assert_eq!(field("bounce_email").compute.as_ref().and_then(|c| c.as_name()), Some("_compute_bounce"));
        assert_eq!(
            field("bounce_formatted").compute.as_ref().and_then(|c| c.as_name()),
            Some("_compute_bounce")
        );
        // catchall_email / catchall_formatted share _compute_catchall
        assert_eq!(field("catchall_email").compute.as_ref().and_then(|c| c.as_name()), Some("_compute_catchall"));
        assert_eq!(
            field("catchall_formatted").compute.as_ref().and_then(|c| c.as_name()),
            Some("_compute_catchall")
        );
        // default_from_email: related, readonly
        let default_from = field("default_from_email");
        assert_eq!(default_from.related.as_deref(), Some("alias_domain_id.default_from_email"));
        assert_eq!(default_from.readonly, Some(true));
        // email_formatted: compute_sudo
        let email_formatted = field("email_formatted");
        assert_eq!(email_formatted.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_email_formatted"));
        assert_eq!(email_formatted.compute_sudo, Some(true));
        // the two colors with their defaults
        assert_eq!(field("email_primary_color").string.as_deref(), Some("Email Button Text"));
        let default_of = |name: &str| match fields.iter().find(|f| f.name == name).unwrap().default.as_ref() {
            Some(odoo_orm::fields::MethodSpec::Static(value)) => value.as_str().map(str::to_string),
            _ => None,
        };
        assert_eq!(default_of("email_primary_color"), Some("#FFFFFF".to_string()));
        assert_eq!(default_of("email_secondary_color"), Some("#875A7B".to_string()));
        assert_eq!(field("email_secondary_color").readonly, Some(false));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResCompany.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_default_alias_domain_id",
                "_compute_bounce",
                "_compute_catchall",
                "_compute_email_formatted",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.depends('alias_domain_id', 'name')
        assert_eq!(flags_of("_compute_bounce").depends, vec!["alias_domain_id".to_string(), "name".to_string()]);
        assert_eq!(flags_of("_compute_catchall").depends, vec!["alias_domain_id".to_string(), "name".to_string()]);
        // @api.depends('partner_id', 'catchall_formatted')
        assert_eq!(
            flags_of("_compute_email_formatted").depends,
            vec!["partner_id".to_string(), "catchall_formatted".to_string()]
        );
    }

    #[test]
    fn test_alias_domain_id_args_are_a_many2one() {
        let fields = ResCompany.fields();
        let alias_domain_id = fields.iter().find(|f| f.name == "alias_domain_id").unwrap();
        assert!(matches!(&alias_domain_id.args, FieldArgs::Many2one { .. }));
    }
}
