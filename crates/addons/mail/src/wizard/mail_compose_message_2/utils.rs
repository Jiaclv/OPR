//! Port of the MISC UTILS of
//! `odoo/addons/mail/wizard/mail_compose_message.py` lines 1674-1756 (unit
//! mail-wiz-mail_compose_message_2): `_evaluate_res_domain`,
//! `_evaluate_res_ids` and `_set_value_from_template` — the composer parsers
//! and the template value setter the computes of the mail_compose_message
//! unit call through `recs.call(...)`.
//!
//! `_evaluate_res_domain` returns the evaluated
//! [`odoo_orm::domains::Domain`] as its legacy list value (the shape a
//! `search` takes); `_evaluate_res_ids` returns the list of ids; both raise
//! the Python errors (the `ValidationError` of the invalid domain and res_ids
//! formats, a `KeyError`-like internal error for an unknown model).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_tools::mail::is_html_empty;

use super::shared::{domain_value, parse_res_ids, res_id_key, ret_object, ret_value};

method! {
    /// `_evaluate_res_domain(self)` (mail_compose_message.py:1674): parse
    /// composer domain, which can be: an already valid list or tuple
    /// (generally in code), a list or tuple as a string (coming from actions).
    /// Void strings are considered as a falsy domain.
    ///
    /// :return: an Odoo domain (list of leaves)
    pub async fn _evaluate_res_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let res_domain = recs.get("res_domain").await?;
        // Python: `if isinstance(self.res_domain, (str, bool)) and not self.res_domain: return Domain.FALSE`
        if matches!(res_domain, Value::Str(_) | Value::Bool(_)) && !res_domain.is_truthy() {
            return Ok(Ret::Value(domain_value(&odoo_orm::domains::Domain::false_())));
        }
        // Python:
        //   try:
        //       domain = self.res_domain
        //       if isinstance(self.res_domain, str): domain = ast.literal_eval(domain)
        //       domain = Domain(domain)
        //       domain.validate(self.env[self.model])
        //   except ValueError as e:
        //       raise ValidationError(_("Invalid domain “%(domain)s” (type “%(domain_type)s”)",
        //                               domain=self.res_domain, domain_type=type(self.res_domain))) from e
        let domain_type = res_domain.type_name();
        let domain_str = match &res_domain {
            // Python prints a string argument raw through `%s`
            Value::Str(text) => text.clone(),
            other => other.py_repr(),
        };
        let invalid = || {
            OdooError::validation(format!(
                "Invalid domain \u{201c}{domain_str}\u{201d} (type \u{201c}{domain_type}\u{201d})"
            ))
        };
        let evaluated = if res_domain.as_str().is_some() {
            // Python: `domain = ast.literal_eval(domain)`
            odoo_tools::safe_eval::const_eval(res_domain.as_str().unwrap_or_default()).map_err(|_| invalid())?
        } else {
            res_domain.clone()
        };
        let domain = odoo_orm::domains::Domain::new_internal(&evaluated).map_err(|_| invalid())?;
        // Python: `domain.validate(self.env[self.model])` — an unknown model is
        // the `KeyError` of `env[...]`
        let model = recs.get("model").await?;
        let target = recs.env().try_model(model.as_str().unwrap_or_default())?;
        domain.validate(&target).await.map_err(|_| invalid())?;
        // the port returns the legacy list shape the `search` entry point takes
        // (the Python `Domain` object itself cannot cross the `Value` boundary)
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_evaluate_res_ids(self)` (mail_compose_message.py:1699): parse
    /// composer res_ids, which can be: an already valid list or tuple
    /// (generally in code), a list or tuple as a string (coming from actions).
    /// Void strings / missing values are evaluated as an empty list.
    ///
    /// Note that 'active_ids' context key is supported at this point as
    /// mailing on big ID list would create issues if stored in database.
    ///
    /// Another context key 'composer_force_res_ids' is temporarily supported
    /// to ease support of accounting wizard, while waiting to implement a
    /// proper solution to language management.
    ///
    /// :return: a list of IDs (empty list in case of falsy strings)
    pub async fn _evaluate_res_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `parse_res_ids(self.env.context.get('composer_force_res_ids') or
        //            self.res_ids or self.env.context.get('active_ids'), self.env) or []`
        // — the first truthy operand wins, else the last one is used
        let res_ids = recs.get("res_ids").await?;
        let active_ids = recs.env().context().get("active_ids").cloned().unwrap_or(Value::Null);
        let chosen = match recs.env().context().get("composer_force_res_ids").filter(|value| value.is_truthy()) {
            Some(force_res_ids) => force_res_ids.clone(),
            None if res_ids.is_truthy() => res_ids,
            None => active_ids,
        };
        let parsed = parse_res_ids(&chosen)?;
        Ok(Ret::Value(Value::from_vec(parsed.iter().map(|res_id| v!(*res_id)))))
    }
}

method! {
    /// `_set_value_from_template(self, template_fname, composer_fname=False)`
    /// (mail_compose_message.py:1720): set composer value from its template
    /// counterpart. In monorecord comment mode, we get directly the rendered
    /// value, giving the real value to the user. Otherwise we get the raw
    /// (unrendered) value from template, as it will be rendered at send time
    /// (for mass mail, whatever the number of contextual records to mail) or
    /// before posting on records (for comment in batch).
    ///
    /// :param str template_fname: name of field on template model, used to
    ///   fetch the value (and maybe render it);
    /// :param str composer_fname: name of field on composer model, when field
    ///   names do not match (e.g. body_html on template used to populate body
    ///   on composer);
    pub async fn _set_value_from_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_fname: String = p.get("template_fname", String::new())?;
        let composer_fname: Option<String> = p.opt("composer_fname")?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `composer_fname = composer_fname or template_fname`
        let composer_fname = composer_fname.filter(|fname| !fname.is_empty()).unwrap_or_else(|| template_fname.clone());

        // fetch template value, check if void
        // Python: `template_value = self.template_id[template_fname] if self.template_id else False`
        let template = recs.recs("template_id").await?;
        let mut template_value = if template.is_empty() {
            Value::Bool(false)
        } else {
            template.get(&template_fname).await?
        };
        // Python: `if template_value and template_fname == 'body_html':
        //              template_value = template_value if not is_html_empty(template_value) else False`
        if template_value.is_truthy() && template_fname == "body_html" {
            template_value = if is_html_empty(template_value.as_str()) {
                Value::Bool(false)
            } else {
                template_value
            };
        }

        if template_value.is_truthy() {
            if recs.get("composition_mode").await?.as_str() == Some("comment")
                && !recs.get("composition_batch").await?.is_truthy()
            {
                // Python:
                //   res_ids = self._evaluate_res_ids()
                //   rendering_res_ids = res_ids or [0]
                //   self[composer_fname] = self.template_id._generate_template(
                //       rendering_res_ids, {template_fname},
                //       recipients_allow_suggested=(self.message_type == 'comment' and not self.subtype_is_log),
                //   )[rendering_res_ids[0]][template_fname]
                let res_ids = ret_value(
                    recs.call("_evaluate_res_ids", &[], &Object::new()).await?,
                    "_evaluate_res_ids",
                )?;
                let mut rendering_res_ids = parse_res_ids(&res_ids)?;
                if rendering_res_ids.is_empty() {
                    rendering_res_ids.push(0);
                }
                let allow_suggested = recs.get("message_type").await?.as_str() == Some("comment")
                    && !recs.get("subtype_is_log").await?.is_truthy();
                let template_values = ret_object(
                    template
                        .call(
                            "_generate_template",
                            &[
                                Value::from_vec(rendering_res_ids.iter().map(|res_id| v!(*res_id))),
                                Value::from_vec(vec![Value::from(template_fname.as_str())]),
                            ],
                            &vals! {"recipients_allow_suggested": allow_suggested},
                        )
                        .await?,
                    "mail.template._generate_template",
                )?;
                let rendered = template_values
                    .get(&res_id_key(rendering_res_ids[0]))
                    .cloned()
                    .unwrap_or(Value::Bool(false))
                    .as_object()
                    .and_then(|values| values.get(&template_fname).cloned())
                    .unwrap_or(Value::Bool(false));
                recs.set(&composer_fname, rendered).await?;
            } else {
                // Python: `self[composer_fname] = self.template_id[template_fname]`
                recs.set(&composer_fname, template_value).await?;
            }
        }
        Ok(Ret::Value(recs.get(&composer_fname).await?))
    }
}
