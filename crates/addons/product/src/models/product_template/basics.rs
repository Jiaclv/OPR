//! Port of `odoo/addons/product/models/product_template.py` lines 30-63
//! (unit product-mdl-product_template): the `default_get` override, the
//! `_default_uom_id` ormcache'd default, the `_read_group_categ_id` group
//! expansion and the two pricelist-rule domains of `ProductTemplate`. The
//! `product_document_ids` lambda domain and the
//! `_check_company_domain = models.check_company_domain_parent_of` class
//! attribute of the class head live here too.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::query::Query;
use odoo_orm::records::ContextReplace;

use super::shared::{ids_of_value, into_value, int_ids_of_value};

method! {
    /// `default_get(self, fields)` (product_template.py:30), `@api.model` —
    /// since ``uom_id`` is required, always fall back on a default (if any)
    /// even when the context gives an empty default value.
    pub(crate) async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // Python: `res = super().default_get(fields)`
        let fields_args = fields.iter().map(|field| Value::from(field.as_str())).collect::<Vec<_>>();
        let res = match cx.call_super(recs, &[Value::from_vec(fields_args)], kwargs).await? {
            Ret::Value(res) => res,
            _ => return Err(OdooError::internal("super().default_get() did not return a dict")),
        };
        let mut res = res
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("super().default_get() did not return a dict"))?;
        // Python: `if 'uom_id' in fields and not res.get('uom_id'):`
        if fields.iter().any(|field| field == "uom_id") && !res.get("uom_id").is_some_and(Value::is_truthy) {
            // Python: `clean_ctxt = dict(self.env.context); clean_ctxt.pop('default_uom_id', None)`
            let mut clean_ctxt = recs.env().context().clone();
            clean_ctxt.shift_remove("default_uom_id");
            // Python: `res['uom_id'] = self.with_context(clean_ctxt).default_get(['uom_id']).get('uom_id', False)`
            // — `with_context({...})` replaces the whole context.
            let with_clean_ctxt = recs.with_context(ContextReplace(clean_ctxt));
            let default_uom = match with_clean_ctxt
                .call("default_get", &[v!(["uom_id"])], &Object::new())
                .await?
            {
                Ret::Value(defaults) => defaults,
                _ => return Err(OdooError::internal("default_get() did not return a dict")),
            };
            let uom_id = default_uom.get("uom_id").cloned().unwrap_or(Value::Bool(false));
            res.insert("uom_id".to_string(), uom_id);
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_default_uom_id(self)` (product_template.py:41), `@api.ormcache()` —
    /// deletion forbidden (at least through unlink).
    pub(crate) async fn _default_uom_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.env.ref('uom.product_uom_unit')`
        let uom = recs
            .env()
            .ref_("uom.product_uom_unit", true)
            .await?
            .ok_or_else(|| OdooError::internal("env.ref('uom.product_uom_unit') returned no record"))?;
        Ok(Ret::Records(uom))
    }
}

method! {
    /// `_read_group_categ_id(self, categories, domain)` (product_template.py:45)
    /// — the `group_expand` of `categ_id`.
    pub(crate) async fn _read_group_categ_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let categories_ids: Vec<Value> = p.get("categories", Vec::new())?;
        let domain: Value = p.get("domain", Value::Null)?;
        p.done()?;
        let _ = domain; // unused, like the Python body
        // Python: `categories = self.env['product.category'].browse(groups)` — the
        // group_expand receives the groups as their ids (contract §13).
        let categories = recs.model("product.category").browse(ids_of_value(&Value::from_vec(categories_ids)));
        // Python: `category_ids = self.env.context.get('default_categ_id')`
        let mut category_ids: Vec<i64> = recs
            .env()
            .context()
            .get("default_categ_id")
            .map(int_ids_of_value)
            .unwrap_or_default();
        // Python: `if not category_ids and self.env.context.get('group_expand'):`
        if category_ids.is_empty() && recs.env().context().get("group_expand").is_some_and(Value::is_truthy) {
            // Python: `category_ids = categories.sudo()._search([], order=categories._order)`
            // — `_search` returns its `Query` as a token (contract §11); Python
            // browses the query, the port executes it for the ids.
            let mut kw = Object::new();
            kw.insert("domain".to_string(), v!([]));
            kw.insert("order".to_string(), Value::from(categories.class().order()));
            let ret = categories.sudo(true).call("_search", &[], &kw).await?;
            let token = into_value(ret);
            let query = Query::from_token(&token).ok_or_else(|| {
                OdooError::internal("product.category._search did not return its query as a token")
            })?;
            category_ids = query.get_result_ids().await?;
        }
        // Python: `return categories.browse(category_ids)`
        Ok(Ret::Records(categories.browse(category_ids)))
    }
}

method! {
    /// `_domain_pricelist_rule_ids(self)` (product_template.py:51): the domain
    /// of `pricelist_rule_ids` (also its `domain=` callable — see the field).
    pub(crate) async fn _domain_pricelist_rule_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(domain_pricelist_rule_ids_value()))
    }
}

/// The body of `_domain_pricelist_rule_ids` (product_template.py:51-59):
/// `(Domain('pricelist_id', '=', False) | Domain('pricelist_id.active', '=', True))
///  & (Domain('product_tmpl_id.active', '=', False) | Domain('product_id', '=', False)
///     | Domain('product_id.active', '=', True))`, in its legacy list form.
pub(crate) fn domain_pricelist_rule_ids_value() -> Value {
    let domain = Domain::condition("pricelist_id", "=", Value::Bool(false))
        .or_(Domain::condition("pricelist_id.active", "=", Value::Bool(true)))
        .and_(
            Domain::condition("product_tmpl_id.active", "=", Value::Bool(false))
                .or_(Domain::condition("product_id", "=", Value::Bool(false)))
                .or_(Domain::condition("product_id.active", "=", Value::Bool(true))),
        );
    Value::from_vec(domain.iter_legacy())
}

method! {
    /// `_domain_fixed_pricelist_rule_ids(self)` (product_template.py:62),
    /// `@api.model` — the domain of `fixed_pricelist_rule_ids` (also its
    /// `domain=` callable — see the field).
    pub(crate) async fn _domain_fixed_pricelist_rule_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._domain_pricelist_rule_ids() & Domain('compute_price', '=', 'fixed')`
        let base = Domain::new_internal(&domain_pricelist_rule_ids_value())?;
        let domain = base.and_(Domain::condition("compute_price", "=", Value::from("fixed")));
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// The `domain=lambda self: [('res_model', '=', self._name)]` of
    /// `product_document_ids` (product_template.py:231) — the callable domain
    /// form (`DomainSpec::Callable`); not a registry method of the class.
    pub(crate) async fn product_document_ids_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let leaf = Value::from_vec(vec![
            Value::from("res_model"),
            Value::from("="),
            Value::from(recs.model_name()),
        ]);
        Ok(Ret::Value(Value::from_vec(vec![leaf])))
    }
}

method! {
    /// The `_check_company_domain = models.check_company_domain_parent_of`
    /// class attribute (product_template.py:27), ported as the method override
    /// the attribute produces.
    pub(crate) async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        let domain = odoo_orm::models_company::check_company_domain_parent_of(recs, &companies).await?;
        Ok(Ret::Value(domain))
    }
}
