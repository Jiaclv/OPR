//! Port of `odoo/addons/mail/models/mail_gateway_allowed.py` (unit
//! mail-mdl-mail_followers): `MailGatewayAllowed` (`mail.gateway.allowed`),
//! the list of trusted email addresses which won't have the quota
//! restriction.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::ret_value;

/// `class MailGatewayAllowed(models.Model)` (mail_gateway_allowed.py:8): list
/// of trusted email address which won't have the quota restriction.
///
/// The incoming emails have a restriction of the number of records they can
/// create with alias, defined by the 2 systems parameters;
/// - mail.gateway.loop.minutes
/// - mail.gateway.loop.threshold
///
/// But we might have some legit use cases for which we want to receive a ton
/// of emails from an automated-source. This model stores those trusted source
/// and this restriction won't apply to them.
pub struct MailGatewayAllowed;

impl ModelDef for MailGatewayAllowed {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.gateway.allowed") // _name
            .description("Mail Gateway Allowed") // _description
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("email").string("Email Address").required(true),
            FieldDef::char("email_normalized")
                .string("Normalized Email")
                .compute("_compute_email_normalized")
                .store(true)
                .index(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('email')
            Method::new("_compute_email_normalized", _compute_email_normalized).depends(&["email"]),
            // @api.model
            Method::new("get_empty_list_help", get_empty_list_help).model(),
        ]
    }
}

method! {
    /// `_compute_email_normalized(self)` (mail_gateway_allowed.py:28),
    /// `@api.depends('email')`.
    pub async fn _compute_email_normalized(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let email = record.get("email").await?;
            // Python assigns the `None` of `tools.email_normalize` to the
            // Char field: the falsy value of the port is `False`.
            let normalized = match email.as_str() {
                Some(email) => odoo_tools::mail::email_normalize(email, true)
                    .map(Value::Str)
                    .unwrap_or(Value::Bool(false)),
                None => Value::Bool(false),
            };
            record.set("email_normalized", normalized).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `get_empty_list_help(help_message)` (mail_gateway_allowed.py:33),
    /// `@api.model`: the empty-list help of the view, with the loop
    /// parameters of the gateway (Python returns a `Markup`; the port
    /// returns the plain HTML string).
    pub async fn get_empty_list_help(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(_help_message): Option<Value> = p.opt("help_message")? else {
            return Err(OdooError::internal(
                "get_empty_list_help() missing 1 required positional argument: 'help_message'",
            ));
        };
        p.done()?;
        // get_int = self.env['ir.config_parameter'].sudo().get_int
        async fn get_int(recs: &Records, param: &str) -> OdooResult<Value> {
            ret_value(
                recs.model("ir.config_parameter").sudo(true).call("get_int", &[v!(param)], &Object::new()).await?,
                "ir.config_parameter.get_int",
            )
        }
        // `LOOP_MINUTES = get_int(...) or 120`
        let loop_minutes = get_int(recs, "mail.gateway.loop.minutes").await?.to_i64().filter(|minutes| *minutes != 0).unwrap_or(120);
        let loop_threshold = get_int(recs, "mail.gateway.loop.threshold").await?.to_i64().filter(|threshold| *threshold != 0).unwrap_or(20);

        Ok(Ret::Value(v!(format!(
            r#"
            <p class="o_view_nocontent_smiling_face">
                Add addresses to the Allowed List
            </p><p>
                To protect you from spam and reply loops, Odoo automatically blocks emails
                coming to your gateway past a threshold of <b>{loop_threshold}</b> emails every <b>{loop_minutes}</b>
                minutes. If there are some addresses from which you need to receive very frequent
                updates, you can however add them below and Odoo will let them go through.
            </p>"#
        ))))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailGatewayAllowed;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.gateway.allowed"));
        assert_eq!(meta.description.as_deref(), Some("Mail Gateway Allowed"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["email", "email_normalized"]);
        let email = fields.iter().find(|f| f.name == "email").unwrap();
        assert_eq!(email.string.as_deref(), Some("Email Address"));
        assert_eq!(email.required, Some(true));
        let normalized = fields.iter().find(|f| f.name == "email_normalized").unwrap();
        assert_eq!(normalized.string.as_deref(), Some("Normalized Email"));
        assert_eq!(normalized.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_email_normalized"));
        assert_eq!(normalized.store, Some(true));
        assert_eq!(normalized.index, Some(odoo_orm::fields::IndexSpec::BTree));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailGatewayAllowed.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_compute_email_normalized", "get_empty_list_help"]);
        // @api.depends('email')
        let compute = methods.iter().find(|m| m.name == "_compute_email_normalized").unwrap();
        assert_eq!(compute.flags.depends, vec!["email"]);
        // @api.model
        let help = methods.iter().find(|m| m.name == "get_empty_list_help").unwrap();
        assert!(help.flags.model);
    }

    /// `_compute_email_normalized` (mail_gateway_allowed.py:28): a normalized
    /// address, and the falsy value when the email is not a valid one
    /// (`tools.email_normalize` with its default `strict=True`).
    #[tokio::test]
    async fn test_compute_email_normalized_values() {
        assert_eq!(
            odoo_tools::mail::email_normalize("Tony@Example.com", true).as_deref(),
            Some("tony@example.com")
        );
        assert_eq!(odoo_tools::mail::email_normalize("not an email", true), None);
    }
}
