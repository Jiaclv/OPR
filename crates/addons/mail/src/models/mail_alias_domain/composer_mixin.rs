//! Port of `odoo/addons/mail/models/mail_composer_mixin.py` (unit
//! mail-mdl-mail_alias_domain): `MailComposerMixin` (`mail.composer.mixin`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SanitizeSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_tools::mail::{html_sanitize, is_html_empty};

use super::ret_value;

/// `BYPASS_RESTRICTED_RENDERING = object()` (mail_render_mixin.py:23): the
/// sentinel the render mixins compare the `bypass_restricted_rendering`
/// context key against. A Python object identity has no `Value`; the port
/// carries this marker string in contexts. Transcribed from the unit of
/// `mail_render_mixin.py`, which is not visible from a unit crate.
/// INTEGRATION: use the `mail.render.mixin` unit's constant and keep the same
/// marker on both sides.
pub(crate) const BYPASS_RESTRICTED_RENDERING: &str = "__opr_bypass_restricted_rendering__";

/// `class MailComposerMixin(models.AbstractModel)` (mail_composer_mixin.py:9):
/// mixin used to edit and render some fields used when sending emails or
/// notifications based on a mail template.
///
/// Main current purpose is to hide details related to subject and body
/// computation and rendering based on a mail.template. It also give the base
/// tools to control who is allowed to edit body, notably when dealing with
/// templating language like inline_template or qweb.
///
/// It is meant to evolve in a near future with upcoming support of qweb and
/// fine grain control of rendering access.
pub struct MailComposerMixin;

impl ModelDef for MailComposerMixin {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // _inherit = ['mail.render.mixin']
            inherit: vec!["mail.render.mixin".to_string()],
            ..ModelMeta::new("mail.composer.mixin") // _name
        }
        .description("Mail Composer Mixin") // _description
        .abstract_() // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Content
            FieldDef::char("subject")
                .string("Subject")
                .compute("_compute_subject")
                .readonly(false)
                .store(true)
                .compute_sudo(false),
            FieldDef::html("body")
                .string("Contents")
                .compute("_compute_body")
                .readonly(false)
                .store(true)
                .compute_sudo(false)
                // `render_options={'post_process': True}`; the `render_engine='qweb'`
                // parameter has no `FieldDef` counterpart (see the status file).
                .html_option("post_process", true)
                .sanitize(SanitizeSpec::EmailOutgoing),
            FieldDef::boolean("body_has_template_value")
                .string("Body content is the same as the template")
                .compute("_compute_body_has_template_value"),
            FieldDef::many2one("template_id", "mail.template")
                .string("Mail Template")
                .domain("[('model', '=', render_model)]"),
            // Language: override mail.render.mixin field, copy template value
            FieldDef::char("lang")
                .compute("_compute_lang")
                .precompute(true)
                .readonly(false)
                .store(true)
                .compute_sudo(false),
            // Access
            FieldDef::boolean("is_mail_template_editor")
                .string("Is Editor")
                .compute("_compute_is_mail_template_editor"),
            FieldDef::boolean("can_edit_body")
                .string("Can Edit Body")
                .compute("_compute_can_edit_body"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('template_id')
            Method::new("_compute_subject", _compute_subject).depends(&["template_id"]),
            // @api.depends('template_id')
            Method::new("_compute_body", _compute_body).depends(&["template_id"]),
            // @api.depends('body', 'template_id')
            Method::new("_compute_body_has_template_value", _compute_body_has_template_value)
                .depends(&["body", "template_id"]),
            // @api.depends('template_id')
            Method::new("_compute_lang", _compute_lang).depends(&["template_id"]),
            // @api.depends_context('uid')
            Method::new("_compute_is_mail_template_editor", _compute_is_mail_template_editor)
                .depends_context(&["uid"]),
            // @api.depends('template_id', 'is_mail_template_editor')
            Method::new("_compute_can_edit_body", _compute_can_edit_body)
                .depends(&["template_id", "is_mail_template_editor"]),
            Method::new("_render_lang", _render_lang),
            Method::new("_render_field", _render_field),
        ]
    }
}

method! {
    /// `_compute_subject(self)` (mail_composer_mixin.py:42),
    /// `@api.depends('template_id')`: computation is coming either from
    /// template, either reset. When having a template with a value set, copy
    /// it. When removing the template, reset it.
    pub async fn _compute_subject(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer_mixin in recs.iter() {
            let template = composer_mixin.recs("template_id").await?;
            let subject = template.get("subject").await?;
            if subject.is_truthy() {
                composer_mixin.set("subject", subject).await?;
            } else if template.is_empty() {
                composer_mixin.set("subject", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_body(self)` (mail_composer_mixin.py:53),
    /// `@api.depends('template_id')`: computation is coming either from
    /// template, either reset. When having a template with a value set, copy
    /// it. When removing the template, reset it.
    pub async fn _compute_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer_mixin in recs.iter() {
            let template = composer_mixin.recs("template_id").await?;
            let body_html = template.get("body_html").await?;
            if !is_html_empty(body_html.as_str()) {
                composer_mixin.set("body", body_html).await?;
            } else if template.is_empty() {
                composer_mixin.set("body", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_body_has_template_value(self)` (mail_composer_mixin.py:64),
    /// `@api.depends('body', 'template_id')`: computes if the current body is
    /// the same as the one from template. Both real and sanitized values are
    /// considered, to avoid editor issues as much as possible.
    pub async fn _compute_body_has_template_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer_mixin in recs.iter() {
            let body = composer_mixin.get("body").await?;
            let template = composer_mixin.recs("template_id").await?;
            if !is_html_empty(body.as_str()) && !template.is_empty() {
                let template_value = template.get("body_html").await?;
                // matching email_outgoing sanitize level
                // Python:
                //   sanitize_vals = {
                //       'output_method': 'html', 'sanitize_attributes': False,
                //       'sanitize_conditional_comments': False, 'sanitize_form': True,
                //       'sanitize_style': True, 'sanitize_tags': False, 'silent': True,
                //       'strip_classes': False, 'strip_style': False,
                //   }
                //   sanitized_template_value = tools.html_sanitize(template_value, **sanitize_vals)
                let sanitized_template_value = html_sanitize(
                    template_value.as_str(),
                    true,  // silent
                    false, // sanitize_tags
                    false, // sanitize_attributes
                    true,  // sanitize_style
                    true,  // sanitize_form
                    false, // sanitize_conditional_comments
                    false, // strip_style
                    false, // strip_classes
                    "html", // output_method
                )?;
                let in_values = template_value.py_eq(&body)
                    || sanitized_template_value
                        .as_deref()
                        .map(|sanitized| body.to_string() == sanitized)
                        .unwrap_or(false);
                composer_mixin.set("body_has_template_value", Value::from(in_values)).await?;
            } else {
                composer_mixin.set("body_has_template_value", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_lang(self)` (mail_composer_mixin.py:90),
    /// `@api.depends('template_id')`: computation is coming either from
    /// template, either reset. When having a template with a value set, copy
    /// it. When removing the template, reset it.
    pub async fn _compute_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer_mixin in recs.iter() {
            let template = composer_mixin.recs("template_id").await?;
            let lang = template.get("lang").await?;
            if lang.is_truthy() {
                composer_mixin.set("lang", lang).await?;
            } else if template.is_empty() {
                composer_mixin.set("lang", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_mail_template_editor(self)` (mail_composer_mixin.py:101),
    /// `@api.depends_context('uid')`.
    pub async fn _compute_is_mail_template_editor(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `is_mail_template_editor = self.env.is_admin()
        //          or self.env.user.has_group('mail.group_mail_template_editor')`
        let is_editor = recs.env().is_admin().await?
            || match recs
                .env()
                .user()
                .call("has_group", &[v!("mail.group_mail_template_editor")], &Object::new())
                .await?
            {
                Ret::Value(value) => value.is_truthy(),
                Ret::None => false,
                Ret::Records(_) => {
                    return Err(OdooError::internal("has_group did not return a value"))
                }
            };
        for record in recs.iter() {
            record.set("is_mail_template_editor", Value::from(is_editor)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_edit_body(self)` (mail_composer_mixin.py:107),
    /// `@api.depends('template_id', 'is_mail_template_editor')`.
    pub async fn _compute_can_edit_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // Python: `record.can_edit_body = record.is_mail_template_editor or not record.template_id`
            let can_edit = record.get("is_mail_template_editor").await?.is_truthy()
                || record.recs("template_id").await?.is_empty();
            record.set("can_edit_body", Value::from(can_edit)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_render_lang(self, res_ids, engine='inline_template')`
    /// (mail_composer_mixin.py:114): given some record ids, return the lang
    /// for each record based on lang field of template or through specific
    /// context-based key. This method enters sudo mode to allow qweb
    /// rendering (which is otherwise reserved for the 'mail template editor'
    /// group') if we consider it safe. Safe means content comes from the
    /// template which is a validated master data. As a summary the heuristic
    /// is :
    ///
    ///   * if no template, do not bypass the check;
    ///   * if record lang and template lang are the same, bypass the check.
    pub async fn _render_lang(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        let engine: Value = p.get("engine", v!("inline_template"))?;
        p.done()?;
        let template = recs.mapped_recs("template_id").await?;
        if template.is_empty() {
            // Do not need to bypass the verification
            return cx.call_super(recs, &[res_ids], &vals! {"engine": engine}).await;
        }

        let composer_value = recs.get("lang").await?;
        let template_value = template.get("lang").await?;

        // Python: `equality = composer_value == template_value or (not composer_value and not template_value)`
        let both_falsy = !composer_value.is_truthy() && !template_value.is_truthy();
        let equality = composer_value.py_eq(&template_value) || both_falsy;
        let is_editor = recs.get("is_mail_template_editor").await?.is_truthy();
        let call_sudo = !is_editor && equality;

        // Python: `record = self.sudo() if call_sudo else self`
        let record = if call_sudo { recs.sudo(true) } else { recs.clone() };
        // Python: `return super(MailComposerMixin, record)._render_lang(res_ids, engine=engine)`
        cx.call_super(&record, &[res_ids], &vals! {"engine": engine}).await
    }
}

method! {
    /// `_render_field(self, field, res_ids, *args, **kwargs)`
    /// (mail_composer_mixin.py:141): render the given field on the given
    /// records. This method enters sudo mode to allow qweb rendering (which
    /// is otherwise reserved for the 'mail template editor' group') if we
    /// consider it safe. Safe means content comes from the template which is
    /// a validated master data. As a summary the heuristic is :
    ///
    ///   * if no template, do not bypass the check;
    ///   * if current user is a template editor, do not bypass the check;
    ///   * if record value and template value are the same (or equals the
    ///     sanitized value in case of an HTML field), bypass the check;
    ///   * for body: if current user cannot edit it, force template value
    ///     back then bypass the check;
    ///
    /// Also provide support to fetch translations on the remote template.
    /// Indeed translations are often done on the master template, not on the
    /// specific composer itself. In that case we need to work on template
    /// value when it has not been modified in the composer.
    pub async fn _render_field(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        // Python: `*args, **kwargs` — forwarded to the template or to super()
        let (extra_args, mut kw_args) = p.remaining();
        let template = recs.mapped_recs("template_id").await?;
        if !recs.contains_field(&field) {
            return Err(OdooError::internal(format!(
                "ValueError: Rendering of {field} is not possible as not defined on template."
            )));
        }

        if template.is_empty() {
            // Do not need to bypass the verification
            // Python: `return super()._render_field(field, res_ids, *args, **kwargs)`
            return cx.call_super(recs, &prepend(field, res_ids, &extra_args), &kw_args).await;
        }

        // template-based access check + translation check
        // Python: `template_field = {'body': 'body_html'}.get(field, field)`
        let template_field = match field.as_str() {
            "body" => "body_html".to_string(),
            _ => field.clone(),
        };
        if !template.contains_field(&template_field) {
            return Err(OdooError::internal(format!(
                "ValueError: Rendering of {field} is not possible as no counterpart on template."
            )));
        }

        let composer_value = recs.get(&field).await?;
        let template_value = template.get(&template_field).await?;
        let translation_asked = kw_args.get("compute_lang").is_some_and(Value::is_truthy)
            || kw_args.get("set_lang").is_some_and(Value::is_truthy);
        // Python: `equality = self.body_has_template_value if field == 'body' else composer_value == template_value`
        let equality = if field == "body" {
            recs.get("body_has_template_value").await?.is_truthy()
        } else {
            composer_value.py_eq(&template_value)
        };

        let mut bypass_restricted = false;
        let is_editor = recs.get("is_mail_template_editor").await?.is_truthy();
        // Python:
        //   if (not self.is_mail_template_editor and field == 'body' and
        //       (not self.can_edit_body or self.body_has_template_value)):
        //       bypass_restricted = True
        //       self.body = self.template_id.body_html
        if !is_editor && field == "body" {
            let can_edit = recs.get("can_edit_body").await?.is_truthy();
            let body_has_template_value = recs.get("body_has_template_value").await?.is_truthy();
            if !can_edit || body_has_template_value {
                bypass_restricted = true;
                // take the previous body which we can trust without HTML
                // editor reformatting
                recs.set("body", template_value.clone()).await?;
            }
        }
        // Python:
        //   if (not self.is_mail_template_editor and field != 'body' and
        //         composer_value == template_value):
        //       bypass_restricted = True
        if !is_editor && field != "body" && composer_value.py_eq(&template_value) {
            bypass_restricted = true;
        }

        if translation_asked && equality {
            // use possibly custom lang template changed on composer instead of
            // original template one
            // Python: `if not kwargs.get('res_ids_lang'): kwargs['res_ids_lang'] = self._render_lang(res_ids)`
            let has_res_ids_lang = kw_args.get("res_ids_lang").is_some_and(Value::is_truthy);
            if !has_res_ids_lang {
                let res_ids_lang = ret_value(
                    recs.call("_render_lang", &[res_ids.clone()], &Object::new()).await?,
                    "_render_lang",
                )?;
                kw_args.insert("res_ids_lang".to_string(), res_ids_lang);
            }
            // Python: `template = self.template_id.with_context(
            //              bypass_restricted_rendering=BYPASS_RESTRICTED_RENDERING)
            //          if bypass_restricted else self.template_id`
            // Python: `return template._render_field(template_field, res_ids, *args, **kwargs)`
            let template_args = prepend(template_field, res_ids, &extra_args);
            if bypass_restricted {
                let marker_template = template.with_context(vals! {"bypass_restricted_rendering": BYPASS_RESTRICTED_RENDERING});
                return marker_template.call("_render_field", &template_args, &kw_args).await;
            }
            return template.call("_render_field", &template_args, &kw_args).await;
        }

        // Python: `record = self.with_context(
        //              bypass_restricted_rendering=BYPASS_RESTRICTED_RENDERING)
        //          if bypass_restricted else self`
        // Python: `return super(MailComposerMixin, record)._render_field(field, res_ids, *args, **kwargs)`
        if bypass_restricted {
            let record = recs.with_context(vals! {"bypass_restricted_rendering": BYPASS_RESTRICTED_RENDERING});
            cx.call_super(&record, &prepend(field, res_ids, &extra_args), &kw_args).await
        } else {
            cx.call_super(recs, &prepend(field, res_ids, &extra_args), &kw_args).await
        }
    }
}

/// `[first, second, *rest]` — the positional arguments of the
/// `_render_field` / `_render_lang` forwards.
fn prepend(first: String, second: Value, rest: &[Value]) -> Vec<Value> {
    let mut args = Vec::with_capacity(rest.len() + 2);
    args.push(Value::from(first));
    args.push(second);
    args.extend(rest.iter().cloned());
    args
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldArgs;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailComposerMixin;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.composer.mixin"));
        assert_eq!(meta.description.as_deref(), Some("Mail Composer Mixin"));
        assert!(meta.abstract_);
        // _inherit = ['mail.render.mixin']
        assert_eq!(meta.inherit, vec!["mail.render.mixin".to_string()]);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailComposerMixin.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "subject",
                "body",
                "body_has_template_value",
                "template_id",
                "lang",
                "is_mail_template_editor",
                "can_edit_body",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // subject = fields.Char('Subject', compute='_compute_subject', readonly=False,
        //                       store=True, compute_sudo=False)
        let subject = field("subject");
        assert_eq!(subject.ty, odoo_orm::fields::FieldType::Char);
        assert_eq!(subject.string.as_deref(), Some("Subject"));
        assert!(matches!(&subject.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_subject"))));
        assert_eq!(subject.readonly, Some(false));
        assert_eq!(subject.store, Some(true));
        assert_eq!(subject.compute_sudo, Some(false));
        // body = fields.Html('Contents', ..., render_engine='qweb',
        //                    render_options={'post_process': True}, sanitize='email_outgoing')
        let body = field("body");
        assert_eq!(body.ty, odoo_orm::fields::FieldType::Html);
        assert_eq!(body.string.as_deref(), Some("Contents"));
        assert!(matches!(&body.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_body"))));
        assert_eq!(body.readonly, Some(false));
        assert_eq!(body.store, Some(true));
        assert_eq!(body.compute_sudo, Some(false));
        let FieldArgs::Html { sanitize, .. } = &body.args else {
            panic!("body is a Html field");
        };
        assert_eq!(*sanitize, Some(SanitizeSpec::EmailOutgoing));
        // template_id = fields.Many2one('mail.template', 'Mail Template',
        //                               domain="[('model', '=', render_model)]")
        let template_id = field("template_id");
        assert_eq!(template_id.comodel(), Some("mail.template"));
        assert_eq!(template_id.string.as_deref(), Some("Mail Template"));
        match &template_id.args {
            odoo_orm::fields::FieldArgs::Many2one { domain, .. } => {
                match domain {
                    odoo_orm::fields::DomainSpec::Expr(expr) => assert_eq!(expr, "[('model', '=', render_model)]"),
                    _ => panic!("template_id domain is not the render_model expression"),
                }
            }
            _ => panic!("template_id is a Many2one"),
        }
        // lang = fields.Char(compute='_compute_lang', precompute=True, readonly=False,
        //                    store=True, compute_sudo=False)
        let lang = field("lang");
        assert!(matches!(&lang.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_lang"))));
        assert_eq!(lang.precompute, Some(true));
        assert_eq!(lang.readonly, Some(false));
        assert_eq!(lang.store, Some(true));
        assert_eq!(lang.compute_sudo, Some(false));
        // the access booleans
        let is_editor = field("is_mail_template_editor");
        assert_eq!(is_editor.string.as_deref(), Some("Is Editor"));
        assert!(matches!(&is_editor.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_is_mail_template_editor"))));
        let can_edit = field("can_edit_body");
        assert_eq!(can_edit.string.as_deref(), Some("Can Edit Body"));
        assert!(matches!(&can_edit.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_can_edit_body"))));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailComposerMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_subject",
                "_compute_body",
                "_compute_body_has_template_value",
                "_compute_lang",
                "_compute_is_mail_template_editor",
                "_compute_can_edit_body",
                "_render_lang",
                "_render_field",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        let subject = method("_compute_subject");
        assert_eq!(subject.flags.depends, vec!["template_id"]);
        let body_value = method("_compute_body_has_template_value");
        assert_eq!(body_value.flags.depends, vec!["body", "template_id"]);
        let editor = method("_compute_is_mail_template_editor");
        assert_eq!(editor.flags.depends_context, vec!["uid"]);
        let can_edit = method("_compute_can_edit_body");
        assert_eq!(can_edit.flags.depends, vec!["template_id", "is_mail_template_editor"]);
    }

    #[test]
    fn test_prepend_builds_the_forwarded_args() {
        let args = prepend("body".to_string(), v!([1, 2]), &[v!(3)]);
        assert_eq!(args, vec![v!("body"), v!([1, 2]), v!(3)]);
    }
}
