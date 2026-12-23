//! Port of the defaults, the model-domain helper, the compute and search
//! methods and the onchange of `MailTemplate`
//! (`odoo/addons/mail/models/mail_template.py`, unit mail-mdl-mail_template).

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::{domain_value, into_value, ret_object, ret_records};

method! {
    /// `default_get(self, fields)` (mail_template.py:24), `@api.model`.
    pub(crate) async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // Python: `res = super(MailTemplate, self).default_get(fields)`
        let fields_args = fields.iter().map(|field| Value::from(field.as_str())).collect::<Vec<_>>();
        let res = match cx.call_super(recs, &[Value::from_vec(fields_args)], kwargs).await? {
            Ret::Value(res) => res,
            _ => return Err(OdooError::internal("super().default_get() did not return a dict")),
        };
        let mut res = res.as_object().cloned().ok_or_else(|| OdooError::internal("super().default_get() did not return a dict"))?;
        // Python: `if res.get('model'): res['model_id'] = self.env['ir.model']._get(res.pop('model')).id`
        if res.get("model").is_some_and(Value::is_truthy) {
            let model = res.shift_remove("model").unwrap_or(Value::Bool(false));
            let ir_model = ret_records(
                recs.model("ir.model").call("_get", &[model], &Object::new()).await?,
                &recs.model("ir.model"),
                "ir.model._get",
            )?;
            res.insert("model_id".to_string(), super::id_or_false(&ir_model)?);
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_get_non_abstract_models_domain(self)` (mail_template.py:31): the
    /// domain of `model_id` (also its `domain=` callable — see the field).
    pub(crate) async fn _get_non_abstract_models_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `registry = self.env.registry; abstract_models = [model for model in
        //              registry if registry[model]._abstract]`
        let abstract_models: Vec<Value> = recs
            .env()
            .registry()
            .models()
            .filter(|class| class.meta.abstract_)
            .map(|class| Value::from(class.name.as_str()))
            .collect();
        // Python: `return [('model', 'not in', abstract_models)]`
        Ok(Ret::Value(Value::from_vec(vec![Value::Tuple(vec![
            Value::from("model"),
            Value::from("not in"),
            Value::from_vec(abstract_models),
        ])])))
    }
}

method! {
    /// `_compute_has_dynamic_reports(self)` (mail_template.py:114),
    /// `@api.depends('model')`.
    pub(crate) async fn _compute_has_dynamic_reports(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `dict(self.env['ir.actions.report'].sudo()._read_group(
        //     domain=[('model', 'in', self.mapped('model'))],
        //     groupby=['model'], aggregates=['id:count'], having=[('__count', '>', 0)]))`
        let models = recs.mapped("model").await?;
        let models = Value::from_vec(models);
        let rows = recs
            .model("ir.actions.report")
            .sudo(true)
            ._read_group(
                &v!([v!(["model", "in", models])]),
                &["model".to_string()],
                &["id:count".to_string()],
                &[v!(["__count", ">", 0])],
                0,
                None,
                None,
            )
            .await?;
        // a row is a `(model, count)` tuple; the map keeps the models with
        // at least one dynamic report
        let mut number_of_dynamic_reports_per_model: Vec<Value> = Vec::new();
        for row in rows {
            if let Some(model) = row.as_slice().and_then(|parts| parts.first()).cloned() {
                number_of_dynamic_reports_per_model.push(model);
            }
        }
        let number_of_dynamic_reports_per_model = Value::from_vec(number_of_dynamic_reports_per_model);
        for template in recs.iter() {
            // Python: `template.has_dynamic_reports = template.model in number_of_dynamic_reports_per_model`
            let model = template.get("model").await?;
            let has = number_of_dynamic_reports_per_model
                .as_slice()
                .unwrap_or_default()
                .iter()
                .any(|candidate| candidate.py_eq(&model));
            template.set("has_dynamic_reports", Value::from(has)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_has_mail_server(self)` (mail_template.py:125).
    pub(crate) async fn _compute_has_mail_server(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `has_mail_server = bool(self.env['ir.mail_server'].sudo().search([], limit=1))`
        let has_mail_server = !recs
            .model("ir.mail_server")
            .sudo(true)
            .search(&v!([]), 0, Some(1), None)
            .await?
            .is_empty();
        for template in recs.iter() {
            template.set("has_mail_server", Value::from(has_mail_server)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_render_model(self)` (mail_template.py:131), `@api.depends('model')`:
    /// an override of `mail.render.mixin`.
    pub(crate) async fn _compute_render_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.render_model = template.model`
            let model = template.get("model").await?;
            template.set("render_model", model).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_write(self)` (mail_template.py:136), `@api.depends_context('uid')`.
    pub(crate) async fn _compute_can_write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `writable_templates = self._filtered_access('write')`
        let writable_templates = recs.filtered_access("write").await?;
        for template in recs.iter() {
            // Python: `template.can_write = template in writable_templates`
            let can_write = writable_templates.contains(&template)?;
            template.set("can_write", Value::from(can_write)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_template_editor(self)` (mail_template.py:142),
    /// `@api.depends_context('uid')`.
    pub(crate) async fn _compute_is_template_editor(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.is_template_editor = self.env.user.has_group('mail.group_mail_template_editor')`
        let has_group = into_value(
            recs.env()
                .user()
                .call("has_group", &[v!("mail.group_mail_template_editor")], &Object::new())
                .await?,
        )
        .is_truthy();
        recs.set("is_template_editor", Value::from(has_group)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_template_category(self)` (mail_template.py:146),
    /// `@api.depends('active', 'description')`: Base templates (or master
    /// templates) are active templates having a description and an XML ID.
    /// User defined templates (no xml id), templates without description or
    /// archived templates are not base templates anymore.
    pub(crate) async fn _compute_template_category(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let deactivated = recs
            .filtered(|template| {
                Box::pin(async move { Ok(!template.get("active").await?.is_truthy()) })
            })
            .await?;
        if !deactivated.is_empty() {
            deactivated.set("template_category", v!("hidden_template")).await?;
        }
        let remaining = recs.difference(&deactivated)?;
        if !remaining.is_empty() {
            // Python: `templates_with_xmlid = {id_ for id_, xids in
            //              remaining._get_external_ids().items()
            //              if any(not xid.startswith('__export__.') for xid in xids)}`
            // — the external ids travel as an `Object` keyed by the decimal
            // string of the record id.
            let external_ids = ret_object(remaining.call("_get_external_ids", &[], &Object::new()).await?, "_get_external_ids")?;
            let mut templates_with_xmlid: Vec<i64> = Vec::new();
            for (id_key, xids) in &external_ids {
                let Ok(id) = id_key.parse::<i64>() else {
                    return Err(OdooError::internal("_get_external_ids keys must be record ids"));
                };
                let exported = xids
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .all(|xid| xid.as_str().is_some_and(|xid| xid.starts_with("__export__.")));
                if !exported {
                    templates_with_xmlid.push(id);
                }
            }
            for template in remaining.iter() {
                let id = super::db_id(&template.id()?)?;
                let with_xmlid = templates_with_xmlid.contains(&id);
                let description = template.get("description").await?;
                if with_xmlid && description.is_truthy() {
                    template.set("template_category", v!("base_template")).await?;
                } else if with_xmlid {
                    template.set("template_category", v!("hidden_template")).await?;
                } else {
                    template.set("template_category", v!("custom_template")).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_template_category(self, operator, value)` (mail_template.py:170),
    /// `@api.model`.
    pub(crate) async fn _search_template_category(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // Python: `if operator != 'in': return NotImplemented`
        if operator != "in" {
            return Err(OdooError::internal("NotImplemented"));
        }
        // Python: `templates_with_xmlid = self.env['ir.model.data'].sudo()._search([
        //              ('model', '=', 'mail.template'), ('module', '!=', '__export__'),
        //          ]).subselect(SQL('res_id'))`
        let search_domain = Domain::condition("model", "=", CondValue::from_value(v!("mail.template")))
            .and_(Domain::condition("module", "!=", CondValue::from_value(v!("__export__"))));
        let query = recs
            .model("ir.model.data")
            .sudo(true)
            ._search(&search_domain, 0, None, None, true, false)
            .await?;
        let subselect = query.subselect(&[query.table().get("res_id")?])?;
        let templates_with_xmlid = CondValue::from(subselect);

        // Python: `domain = Domain.FALSE` then the three `|=` branches
        let mut domain = Domain::false_();
        let in_value = |category: &str| {
            value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .any(|item| item.as_str() == Some(category))
        };
        if in_value("hidden_template") {
            domain = domain.or_(
                Domain::condition("active", "=", CondValue::from_value(v!(false))).or_(
                    Domain::condition("description", "=", CondValue::from_value(v!(false)))
                        .and_(Domain::condition("id", "in", templates_with_xmlid.clone())),
                ),
            );
        }
        if in_value("base_template") {
            domain = domain.or_(
                Domain::condition("active", "=", CondValue::from_value(v!(true)))
                    .and_(Domain::condition("description", "!=", CondValue::from_value(v!(false))))
                    .and_(Domain::condition("id", "in", templates_with_xmlid.clone())),
            );
        }
        if in_value("custom_template") {
            domain = domain.or_(
                Domain::condition("active", "=", CondValue::from_value(v!(true)))
                    .and_(Domain::condition("id", "not in", templates_with_xmlid)),
            );
        }
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_onchange_model(self)` (mail_template.py:193), `@api.onchange("model")`.
    pub(crate) async fn _onchange_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let templates = recs.filtered_field("model").await?;
        for template in templates.iter() {
            let model = template.get("model").await?;
            let Some(model) = model.as_str() else { continue };
            if !super::model_has_template_defaults(&template, model) {
                continue;
            }
            // Python: `upd_values = target._mail_template_default_values(); template.update(upd_values)`
            let upd_values = ret_object(
                recs.env().model(model).call("_mail_template_default_values", &[], &Object::new()).await?,
                "_mail_template_default_values",
            )?;
            template.update(upd_values).await?;
        }
        Ok(Ret::None)
    }
}
