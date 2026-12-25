//! Port of `odoo/addons/product/models/product_template.py` lines 958-1047
//! (unit product-mdl-product_template): the display name compute, the
//! `_search_display_name` override (with the `product.product` UNION ALL), the
//! `name_search` override and the three action methods of `ProductTemplate`.

use odoo::prelude::*;
use odoo_orm::domains::{Domain, NEGATIVE_CONDITION_OPERATORS, sql_token};
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_tools::sql::{SQL, SqlArg};

use super::shared::{id_or_false, ids_list, into_value, ret_object};

method! {
    /// `_compute_display_name(self)` (product_template.py:960),
    /// `@api.depends('name', 'default_code')`,
    /// `@api.depends_context('formatted_display_name', 'display_default_code')`.
    pub(crate) async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `display_default_code = self.env.context.get('display_default_code', True)`
        let display_default_code =
            recs.env().context().get("display_default_code").map_or(true, Value::is_truthy);
        for template in recs.iter() {
            let name = template.get("name").await?;
            let default_code = template.get("default_code").await?;
            // Python: `if not template.name: template.display_name = False`
            if !name.is_truthy() {
                template.set("display_name", false).await?;
            } else if !(display_default_code && default_code.is_truthy()) {
                // Python: `elif not (display_default_code and template.default_code):
                //          template.display_name = template.name`
                template.set("display_name", name).await?;
            } else if recs.env().context().get("formatted_display_name").is_some_and(Value::is_truthy) {
                // Python: `code_prefix = f'\t--{template.default_code}--'
                //          template.display_name = f'{template.name}{code_prefix}'`
                let code_prefix = format!("\t--{}--", default_code.to_string());
                template.set("display_name", format!("{}{}", name.to_string(), code_prefix)).await?;
            } else {
                // Python: `code_prefix = f'[{template.default_code}] '
                //          template.display_name = f'{code_prefix}{template.name}'`
                let code_prefix = format!("[{}] ", default_code.to_string());
                template.set("display_name", format!("{code_prefix}{}", name.to_string())).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_display_name(self, operator, value)` (product_template.py:975),
    /// `@api.model` — also search the variants when the context asks for it
    /// (`search_product_product`, the default of `bool(value)`).
    pub(crate) async fn _search_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", "ilike".to_string())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // Python: `domain = super()._search_display_name(operator, value)` — the base
        // domain, in its legacy list form.
        let mut domain = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(domain) => Domain::new_internal(&domain)?,
            _ => {
                return Err(OdooError::internal(
                    "super()._search_display_name() did not return a domain",
                ))
            }
        };
        // Python: `if self.env.context.get('search_product_product', bool(value)):`
        let search_product_product = recs
            .env()
            .context()
            .get("search_product_product")
            .map_or(value.is_truthy(), Value::is_truthy);
        if search_product_product {
            if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
                // Python: `domain = Domain.AND([domain, [('product_variant_ids', operator, value)]])`
                domain = domain.and_(Domain::condition("product_variant_ids", operator.as_str(), value));
            } else {
                // Python: `query = SQL("""((%s) UNION ALL (%s))""", self._search(domain).select(),
                //          self._search([("product_variant_ids", operator, value)]).select())`
                let templates_query = recs._search(&domain, 0, None, None, true, false).await?;
                let variants_domain = Domain::condition("product_variant_ids", operator.as_str(), value);
                let variants_query = recs._search(&variants_domain, 0, None, None, true, false).await?;
                let query = SQL::format(
                    "((%s) UNION ALL (%s))",
                    [SqlArg::Sql(templates_query.select(&[])?), SqlArg::Sql(variants_query.select(&[])?)],
                )?;
                // Python: `domain = [('id', 'in', query)]` — an SQL object in a domain
                // leaf crosses as a token (contract §11).
                return Ok(Ret::Value(Value::from_vec(vec![Value::from_vec(vec![
                    Value::from("id"),
                    Value::from("in"),
                    sql_token::to_token(query),
                ])])));
            }
        }
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `name_search(self, name='', domain=None, operator='ilike', limit=100)`
    /// (product_template.py:990), `@api.model` — only use the product.product
    /// heuristics if there is a search term and the domain does not specify a
    /// match on `product.template` IDs.
    pub(crate) async fn name_search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let domain: Option<Value> = p.opt("domain")?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        let limit: i64 = p.get("limit", 100)?;
        p.done()?;
        // Python: `any(term[0] == 'id' for term in (domain or []))` — the string
        // operator terms ('&', '|') give a one-character `term[0]`, never 'id'.
        let has_id_term = domain
            .as_ref()
            .and_then(Value::as_slice)
            .map(|terms| {
                terms
                    .iter()
                    .any(|term| term.idx(0).map(|field| field.py_eq(&Value::from("id"))).unwrap_or(false))
            })
            .unwrap_or(false);
        let mut self_obj = recs.clone();
        if !recs.env().context().contains_key("search_product_product") && has_id_term {
            // Python: `self_obj = self_obj.with_context(search_product_product=False)`
            self_obj = self_obj.with_context(vals! {"search_product_product": false});
        }
        // Python: `return super(ProductTemplate, self_obj).name_search(name, domain, operator, limit)`
        // — the super() is bound to ``self_obj``.
        let super_args = vec![
            Value::from(name.as_str()),
            domain.clone().unwrap_or(Value::Null),
            Value::from(operator.as_str()),
            Value::from(limit),
        ];
        cx.call_super(&self_obj, &super_args, &Object::new()).await
    }
}

method! {
    /// `action_open_label_layout(self)` (product_template.py:1000).
    pub(crate) async fn action_open_label_layout(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if any(product_tmpl.type == 'service' for product_tmpl in self):`
        for product_tmpl in recs.iter() {
            if product_tmpl.get("type").await?.py_eq(&Value::from("service")) {
                // Python: `raise ValidationError(_('Labels cannot be printed for products of service type'))`
                return Err(OdooError::validation(
                    "Labels cannot be printed for products of service type",
                ));
            }
        }
        // Python: `action = self.env['ir.actions.act_window']._for_xml_id('product.action_open_label_layout')`
        let mut action = ret_object(
            recs.model("ir.actions.act_window")
                .call("_for_xml_id", &[v!("product.action_open_label_layout")], &Object::new())
                .await?,
            "ir.actions.act_window._for_xml_id",
        )?;
        // Python: `action['context'] = {'default_product_tmpl_ids': self.ids}`
        let context = vals! {"default_product_tmpl_ids": ids_list(recs)?};
        action.insert("context".to_string(), Value::Object(context));
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `action_open_documents(self)` (product_template.py:1008), `@api.readonly`.
    pub(crate) async fn action_open_documents(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `'context': {'default_res_model': self._name, 'default_res_id': self.id,
        //          'default_company_id': self.company_id.id,}`
        let mut context = Object::new();
        context.insert("default_res_model".to_string(), Value::from(recs.model_name()));
        context.insert("default_res_id".to_string(), id_or_false(recs)?);
        context.insert(
            "default_company_id".to_string(),
            id_or_false(&recs.recs("company_id").await?)?,
        );
        // Python: `'domain': self._get_product_document_domain()`
        let domain = into_value(recs.call("_get_product_document_domain", &[], &Object::new()).await?);
        // Python: `'help': """...""" % (_("Upload files to your product"), _("Use this feature
        //          to store any files you would like to share with your customers"),
        //          _("(e.g: product description, ebook, legal notice, ...)."))`
        let help = format!(
            "
                <p class=\"o_view_nocontent_smiling_face\">
                    {}
                </p>
                <p>
                    {}
                    <br/>
                    {}
                </p>
            ",
            "Upload files to your product",
            "Use this feature to store any files you would like to share with your customers",
            "(e.g: product description, ebook, legal notice, ...).",
        );
        let mut result = Object::new();
        result.insert("name".to_string(), v!("Documents"));
        result.insert("type".to_string(), v!("ir.actions.act_window"));
        result.insert("res_model".to_string(), v!("product.document"));
        result.insert("view_mode".to_string(), v!("kanban,list,form"));
        result.insert("context".to_string(), Value::Object(context));
        result.insert("domain".to_string(), domain);
        result.insert("target".to_string(), v!("current"));
        result.insert("help".to_string(), Value::from(help));
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `action_open_packaging_barcodes(self)` (product_template.py:1038).
    pub(crate) async fn action_open_packaging_barcodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let variants = recs.recs("product_variant_ids").await?;
        // Python: `action = self.env['ir.actions.act_window']._for_xml_id('product.product_uom_action_view_list')`
        let mut action = ret_object(
            recs.model("ir.actions.act_window")
                .call("_for_xml_id", &[v!("product.product_uom_action_view_list")], &Object::new())
                .await?,
            "ir.actions.act_window._for_xml_id",
        )?;
        // Python: `action['domain'] = [('product_id', 'in', variants.ids)]`
        let domain = Value::from_vec(vec![Value::from_vec(vec![
            Value::from("product_id"),
            Value::from("in"),
            ids_list(&variants)?,
        ])]);
        action.insert("domain".to_string(), domain);
        // Python: `action['context'] = {'default_product_id': variants[0].id, 'product_ids': variants.ids,}`
        let mut context = Object::new();
        context.insert("default_product_id".to_string(), id_or_false(&variants.at(0)?)?);
        context.insert("product_ids".to_string(), ids_list(&variants)?);
        action.insert("context".to_string(), Value::Object(context));
        Ok(Ret::Value(Value::Object(action)))
    }
}
