//! Port of the search handlers of
//! `odoo/addons/product/models/product_product.py` (unit
//! product-mdl-product_product): `default_get`, the field search methods,
//! `_search`, `_search_display_name`, `name_search`, `view_header_get`,
//! `get_empty_list_help`, `search_panel_select_range` and the
//! `_compute_display_name` override (product_product.py:29-37, :195-211,
//! :550-562, :587-590, :1029-1222, :1387-1392, :1467-1472).

use regex::Regex;
use std::sync::OnceLock;

use odoo::prelude::*;
use odoo_orm::domains::{sql_token, Domain};
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::query::Query;
use odoo_orm::records::Records;

use crate::product_product::{db_ids_of_value, ret_object, ret_value};

/// `r'(\[(.*?)\])'` of `_search_display_name` and `name_search`.
static BRACKET_CODE: OnceLock<Regex> = OnceLock::new();

fn bracket_code() -> &'static Regex {
    BRACKET_CODE.get_or_init(|| Regex::new(r"(\[(.*?)\])").unwrap())
}

/// Python `Domain(domain or Domain.TRUE)`: the domain argument, or TRUE when
/// falsy.
fn domain_or_true(domain: Option<&Value>) -> OdooResult<Domain> {
    match domain.filter(|domain| domain.is_truthy()) {
        Some(domain) => Domain::new(domain),
        None => Ok(Domain::true_()),
    }
}

method! {
    /// `default_get(self, fields)` (product_product.py:30), `@api.model`.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        let mut res = ret_object(cx.call_super(recs, args, kwargs).await?, "default_get super")?;
        // Python: `if 'uom_id' in fields and not res.get('uom_id'):`
        if fields.iter().any(|name| name == "uom_id")
            && !res.get("uom_id").map(Value::is_truthy).unwrap_or(false)
        {
            // Since uom is required, always fallback on a default (if any) even when the context
            // gives an empty default value. Delegating to the product template default_get override
            // as it already handles erroneous `{'default_uom_id': False}` context value.
            let template_defaults = ret_object(
                recs.model("product.template")
                    .call("default_get", &[v!(["uom_id"])], &Object::new())
                    .await?,
                "product.template.default_get",
            )?;
            res.insert(
                "uom_id".to_string(),
                template_defaults.get("uom_id").cloned().unwrap_or(Value::Bool(false)),
            );
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_search_is_in_catalog_order(self, operator, value)`
    /// (product_product.py:195).
    pub async fn _search_is_in_catalog_order(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // Python: `return NotImplemented` — the ORM then raises NotImplementedError
        if operator != "in" {
            return Err(OdooError::internal(
                "NotImplemented: catalog_is_in_order search supports only the 'in' operator",
            ));
        }
        let ctx = recs.env().context();
        let order_id = ctx.get("order_id").cloned().unwrap_or(Value::Bool(false));
        let order_model = ctx.get("product_catalog_order_model").cloned().unwrap_or(Value::Bool(false));
        let line_field = ctx.get("child_field").cloned().unwrap_or(Value::Bool(false));
        // Python: `if not (order_id and order_model and line_field): return []`
        if !(order_id.is_truthy() && order_model.is_truthy() && line_field.is_truthy()) {
            return Ok(Ret::Value(v!([])));
        }
        // Python: `order = self.env[order_model].browse(order_id)`
        let order = recs
            .env()
            .model(order_model.as_str().unwrap_or_default())
            .browse(db_ids_of_value(&order_id).into_iter().map(Id::Db).collect::<Vec<_>>());
        // Python: `child_model = order._fields[line_field].comodel_name`
        //         `parent_field = order._fields[line_field].inverse_name`
        let field = order.class().get_field(line_field.as_str().unwrap_or_default())?;
        let child_model = field.comodel().unwrap_or_default().to_string();
        let parent_field =
            odoo_orm::fields_relational::one2many_inverse_name(field).unwrap_or_else(|| line_field.to_string());
        // Python: `subquery = self.env[child_model]._search([(parent_field, "=", order.id)])`
        let subquery_value = ret_value(
            order
                .env()
                .model(&child_model)
                .call("_search", &[v!([v!([parent_field, "=", order.id()?.to_value()])])], &Object::new())
                .await?,
            "the child model _search",
        )?;
        let subquery =
            Query::from_token(&subquery_value).ok_or_else(|| OdooError::internal("the child model _search did not return a query token"))?;
        // Python: `return [("id", "in", subquery.subselect(subquery.table.product_id))]`
        let product_id_sql = subquery.table().get("product_id")?;
        let subselect = subquery.subselect(std::slice::from_ref(&product_id_sql))?;
        Ok(Ret::Value(v!([v!(["id", "in", sql_token::to_token(subselect)])])))
    }
}

method! {
    /// `_search_virtual_available(self, operator, value)` (product_product.py:550).
    pub async fn _search_virtual_available(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._search_product_quantity(operator, value, 'virtual_available')`
        recs.call("_search_product_quantity", args, &Object::new()).await
    }
}

method! {
    /// `_search_incoming_qty(self, operator, value)` (product_product.py:553).
    pub async fn _search_incoming_qty(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._search_product_quantity(operator, value, 'incoming_qty')`
        recs.call("_search_product_quantity", args, &Object::new()).await
    }
}

method! {
    /// `_search_outgoing_qty(self, operator, value)` (product_product.py:556).
    pub async fn _search_outgoing_qty(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._search_product_quantity(operator, value, 'outgoing_qty')`
        recs.call("_search_product_quantity", args, &Object::new()).await
    }
}

method! {
    /// `_search_product_quantity(self, operator, value, field)`
    /// (product_product.py:559): order the search on `id` to prevent the
    /// default order on the product name which slows down the search.
    pub async fn _search_product_quantity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        let field: String = p.get("field", String::new())?;
        p.done()?;
        // Python: `ids = self.with_context(prefetch_fields=False)
        //     .search_fetch([], [field], order='id')
        //     .filtered_domain([(field, operator, value)]).ids`
        let ids = recs
            .with_context(vals! {"prefetch_fields": false})
            .search_fetch(&v!([]), Some(&[field.as_str()]), 0, None, Some("id"))
            .await?;
        let filtered = ids
            .filtered_domain(&Domain::leaf(&Value::from(field.as_str()), &Value::from(operator.as_str()), &value)?)
            .await?;
        let ids = Value::from_vec(filtered.int_ids()?.into_iter().map(Value::Int).collect::<Vec<Value>>());
        // Python: `return [('id', 'in', ids)]`
        Ok(Ret::Value(v!([v!(["id", "in", ids])])))
    }
}

method! {
    /// `_search_all_product_tag_ids(self, operator, operand)`
    /// (product_product.py:587).
    pub async fn _search_all_product_tag_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
        if odoo_orm::domains::operators::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal(
                "NotImplemented: _search_all_product_tag_ids supports only positive operators",
            ));
        }
        // Python: `return ['|', ('product_tag_ids', operator, operand),
        //     ('additional_product_tag_ids', operator, operand)]`
        Ok(Ret::Value(v!([
            "|",
            v!(["product_tag_ids", operator.clone(), operand.clone()]),
            v!(["additional_product_tag_ids", operator, operand]),
        ])))
    }
}

method! {
    /// `_search(self, domain, *args, **kwargs)` (product_product.py:1030),
    /// `@api.model`.
    pub async fn _search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let (rest_args, rest_kwargs) = p.remaining();
        // TDE FIXME: strange
        // Python: `if self.env.context.get('search_default_categ_id'):`
        let new_args: Vec<Value> = match recs.env().context().get("search_default_categ_id").cloned() {
            Some(categ_id) if categ_id.is_truthy() => {
                // Python: `domain = Domain(domain) & Domain('categ_id', 'child_of',
                //     self.env.context['search_default_categ_id'])`
                let domain = Domain::new(&domain)?.and_(Domain::condition("categ_id", "child_of", categ_id));
                vec![Value::from_vec(domain.iter_legacy())]
            }
            _ => vec![domain],
        };
        // Python: `return super()._search(domain, *args, **kwargs)`
        cx.call_super(recs, &[new_args, rest_args.to_vec()].concat().as_slice(), &rest_kwargs).await
    }
}

method! {
    /// `_compute_display_name(self)` (product_product.py:1038),
    /// `@api.depends('name', 'default_code', 'product_tmpl_id', 'purchase_ok')`,
    /// `@api.depends_context('display_default_code', 'seller_id', 'company_id',
    /// 'partner_id', 'formatted_display_name', 'lang')`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let context = recs.env().context();
        // Python: the `get_display_name` closure, closed over the context
        let display_default_code = context.get("display_default_code").map(Value::is_truthy).unwrap_or(true);
        let formatted_display_name = context.get("formatted_display_name").map(Value::is_truthy).unwrap_or(false);
        let get_display_name =
            |name: String, code: String| -> String {
                if display_default_code && !code.is_empty() {
                    if formatted_display_name {
                        return format!("{name}\t--{code}--");
                    }
                    return format!("[{code}] {name}");
                }
                name
            };
        // Python: `partner_id = self.env.context.get('partner_id')`
        let partner_id = context.get("partner_id").cloned().unwrap_or(Value::Bool(false));
        let mut partner_ids: Vec<i64> = Vec::new();
        if partner_id.is_truthy() {
            partner_ids.push(partner_id.as_i64().unwrap_or_default());
            // Python: `self.env['res.partner'].browse(partner_id).commercial_partner_id.id`
            let commercial = recs
                .model("res.partner")
                .browse(vec![Id::Db(partner_id.as_i64().unwrap_or_default())])
                .recs("commercial_partner_id")
                .await?
                .get("id")
                .await?;
            if let Some(id) = commercial.as_i64() {
                partner_ids.push(id);
            }
        }
        let company_id = context.get("company_id").cloned().unwrap_or(Value::Bool(false));
        // all user don't have access to seller and partner
        // check access and use superuser
        recs.check_access("read").await?;
        // Python: `product_template_ids = self.sudo().product_tmpl_id.ids`
        let product_template_ids = Value::from_vec(
            recs.sudo(true).recs("product_tmpl_id").await?.int_ids()?.into_iter().map(Value::Int).collect::<Vec<Value>>(),
        );
        // Python: the `supplier_info_by_template` prefetch — an insertion-order
        // `{template_id: [supplier infos]}` dict
        let mut supplier_info_by_template: Vec<(Value, Vec<Records>)> = Vec::new();
        if !partner_ids.is_empty() {
            // prefetch the fields used by the `display_name`
            let supplier_info = recs.model("product.supplierinfo").sudo(true).search_fetch(
                &v!([
                    v!(["product_tmpl_id", "in", product_template_ids]),
                    v!(["partner_id", "in", Value::from_vec(partner_ids.iter().copied().map(Value::Int).collect::<Vec<Value>>())]),
                    v!(["product_tmpl_id.purchase_ok", "=", true]),
                ]),
                Some(&["product_tmpl_id", "product_id", "company_id", "product_name", "product_code"]),
                0,
                None,
                None,
            ).await?;
            for info in supplier_info.iter() {
                let template_id = info.recs("product_tmpl_id").await?.get("id").await?;
                match supplier_info_by_template.iter_mut().find(|(key, _)| key.py_eq(&template_id)) {
                    Some((_, infos)) => infos.push(info.clone()),
                    None => supplier_info_by_template.push((template_id, vec![info.clone()])),
                }
            }
        }
        for product in recs.sudo(true).iter() {
            // Python: `variant = product.product_template_attribute_value_ids._get_combination_name()`
            let variant = ret_value(
                product
                    .recs("product_template_attribute_value_ids")
                    .await?
                    .call("_get_combination_name", &[], &Object::new())
                    .await?,
                "product.template.attribute.value._get_combination_name",
            )?;
            // Python: `name = variant and "%s (%s)" % (product.name, variant) or product.name`
            // — `name` is delegated to the template
            let product_name = product.get("name").await?.to_string();
            let name = if variant.is_truthy() {
                format!("{product_name} ({})", variant.to_string())
            } else {
                product_name.clone()
            };
            // Python: `sellers = self.env['product.supplierinfo'].sudo().browse(
            //     self.env.context.get('seller_id')) or []` — the port keeps the
            // sellers in a list of records (Python mixes a recordset and lists)
            let seller_id = context.get("seller_id").cloned().unwrap_or(Value::Bool(false));
            let mut sellers: Vec<Records> = recs
                .model("product.supplierinfo")
                .sudo(true)
                .browse(db_ids_of_value(&seller_id).into_iter().map(Id::Db).collect::<Vec<_>>())
                .iter()
                .collect();
            if sellers.is_empty() && !partner_ids.is_empty() {
                // Python: `product_supplier_info = supplier_info_by_template.get(
                //     product.product_tmpl_id, [])`
                let template_id = product.recs("product_tmpl_id").await?.get("id").await?;
                let empty: Vec<Records> = Vec::new();
                let supplier_info = supplier_info_by_template
                    .iter()
                    .find(|(key, _)| key.py_eq(&template_id))
                    .map(|(_, infos)| infos)
                    .unwrap_or(&empty);
                // Python: `sellers = [x for x in product_supplier_info
                //     if x.product_id and x.product_id == product]`
                let mut specific: Vec<Records> = Vec::new();
                for x in supplier_info {
                    let info_product = x.recs("product_id").await?;
                    if !info_product.is_empty() && info_product == product {
                        specific.push(x.clone());
                    }
                }
                if !specific.is_empty() {
                    sellers = specific;
                } else {
                    // Python: `sellers = [x for x in product_supplier_info if not x.product_id]`
                    for x in supplier_info {
                        if x.recs("product_id").await?.is_empty() {
                            sellers.push(x.clone());
                        }
                    }
                }
                // Filter out sellers based on the company. This is done afterwards for a better
                // code readability. At this point, only a few sellers should remain, so it should
                // not be a performance issue.
                // Python: `if company_id: sellers = [x for x in sellers
                //     if x.company_id.id in [company_id, False]]`
                if company_id.is_truthy() {
                    let mut filtered: Vec<Records> = Vec::new();
                    for x in &sellers {
                        let seller_company = x.recs("company_id").await?.get("id").await?;
                        if seller_company.py_eq(&company_id) || !seller_company.is_truthy() {
                            filtered.push(x.clone());
                        }
                    }
                    sellers = filtered;
                }
            }
            if !sellers.is_empty() {
                let mut temp: Vec<String> = Vec::with_capacity(sellers.len());
                for s in &sellers {
                    // Python: `seller_variant = s.product_name and (variant and
                    //     "%s (%s)" % (s.product_name, variant) or s.product_name) or False`
                    let product_name = s.get("product_name").await?;
                    let seller_variant = if product_name.is_truthy() {
                        if variant.is_truthy() {
                            Value::from(format!("{} ({})", product_name.to_string(), variant.to_string()))
                        } else {
                            product_name
                        }
                    } else {
                        Value::Bool(false)
                    };
                    // Python: `get_display_name(seller_variant or name,
                    //     s.product_code or product.default_code)`
                    let name_or_variant =
                        if seller_variant.is_truthy() { seller_variant.to_string() } else { name.clone() };
                    let product_code = s.get("product_code").await?;
                    let code = if product_code.is_truthy() { product_code } else { product.get("default_code").await? };
                    temp.push(get_display_name(name_or_variant, code.to_string()));
                }
                // => Feature drop here, one record can only have one display_name now, instead separate with `,`
                // Remove this comment
                // Python: `product.display_name = ", ".join(unique(temp))`
                let mut unique: Vec<String> = Vec::new();
                for item in temp {
                    if !unique.contains(&item) {
                        unique.push(item);
                    }
                }
                product.set("display_name", Value::from(unique.join(", "))).await?;
            } else {
                // Python: `product.display_name = get_display_name(name, product.default_code)`
                let code = product.get("default_code").await?;
                product.set("display_name", Value::from(get_display_name(name, code.to_string()))).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_display_name(self, operator, value)` (product_product.py:1101),
    /// `@api.model`.
    pub async fn _search_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let is_positive = !odoo_orm::domains::operators::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str());
        // Python: `template_domains = [[('name', operator, value)]]`
        //         `product_domains = [[('default_code', operator, value)]]`
        let template_domains: Vec<Value> = vec![v!([v!(["name", operator.clone(), value.clone()])])];
        let mut product_domains: Vec<Value> = vec![v!([v!(["default_code", operator.clone(), value.clone()])])];
        if operator == "in" {
            // Python: `product_domains.append([('barcode', 'in', value)])`
            product_domains.push(v!([v!(["barcode", "in", value.clone()])]));
            for item in value.as_slice().unwrap_or_default() {
                if let Some(text) = item.as_str() {
                    if let Some(code) = bracket_code().captures(text).and_then(|c| c.get(2)) {
                        product_domains.push(v!([v!(["default_code", "=", code.as_str()])]));
                    }
                }
            }
        } else if operator.ends_with("like") && is_positive {
            // Python: `product_domains.append([('barcode', 'in', [value])])`
            product_domains.push(v!([v!(["barcode", "in", v!([value.clone()])])]));
            if let Some(text) = value.as_str() {
                if let Some(code) = bracket_code().captures(text).and_then(|c| c.get(1)) {
                    product_domains.push(v!([v!(["default_code", "=", code.as_str()])]));
                }
            }
        }
        // AND clauses properly hit indexes so no need for custom sql in this case.
        // Python: `supplier_domain = []`
        let supplier_domain: Vec<Value> = match recs.env().context().get("partner_id").filter(|v| v.is_truthy()) {
            Some(partner_id) => vec![
                v!(["partner_id", "=", partner_id.clone()]),
                v!("|"),
                v!(["product_code", operator.clone(), value.clone()]),
                v!(["product_name", operator.clone(), value.clone()]),
            ],
            None => Vec::new(),
        };
        // Python: `if operator in Domain.NEGATIVE_OPERATORS:`
        if !is_positive {
            let mut domains: Vec<Domain> = Vec::new();
            for domain in template_domains.iter().chain(product_domains.iter()) {
                domains.push(Domain::new(domain)?);
            }
            if !supplier_domain.is_empty() {
                domains.push(Domain::new(&v!([v!(["product_tmpl_id.seller_ids", "any", Value::from_vec(supplier_domain)])]))?);
            }
            // Python: `return Domain.AND(domains)`
            return Ok(Ret::Value(Value::from_vec(Domain::and_all(domains).iter_legacy())));
        }
        // Disable active_test to simplify subqueries
        let self_no_active_test = recs.with_context(vals! {"active_test": false});
        // Python: `queries = [
        //     self_no_active_test._search([('product_tmpl_id', 'in',
        //         self_no_active_test.env['product.template']._search(Domain.OR(template_domains)))]),
        //     self_no_active_test._search(Domain.OR(product_domains)),
        // ]`
        let template_search = Domain::or_all(
            template_domains.iter().map(Domain::new).collect::<OdooResult<Vec<Domain>>>()?,
        );
        let product_template_query = ret_value(
            recs.model("product.template")
                .call("_search", &[Value::from_vec(template_search.iter_legacy())], &Object::new())
                .await?,
            "product.template._search",
        )?;
        let mut queries: Vec<Value> = vec![
            v!([v!(["product_tmpl_id", "in", product_template_query])]),
            ret_value(
                self_no_active_test
                    .call(
                        "_search",
                        &[Value::from_vec(
                            Domain::or_all(product_domains.iter().map(Domain::new).collect::<OdooResult<Vec<Domain>>>()?)
                                .iter_legacy(),
                        )],
                        &Object::new(),
                    )
                    .await?,
                "product.product._search",
            )?,
        ];
        if !supplier_domain.is_empty() {
            // Python: `queries.append(self_no_active_test._search([
            //     ('product_tmpl_id', 'in',
            //      self_no_active_test.env['product.supplierinfo']._search(supplier_domain)
            //          .subselect(SQL('product_tmpl_id')))]))`
            let supplier_query_value = ret_value(
                recs.model("product.supplierinfo")
                    .call("_search", &[Value::from_vec(supplier_domain)], &Object::new())
                    .await?,
                "product.supplierinfo._search",
            )?;
            let supplier_query = Query::from_token(&supplier_query_value)
                .ok_or_else(|| OdooError::internal("product.supplierinfo._search did not return a query token"))?;
            let subselect = supplier_query.subselect(&[odoo_tools::sql::SQL::new("product_tmpl_id")?])?;
            let leaf = v!([v!(["product_tmpl_id", "in", sql_token::to_token(subselect)])]);
            let supplier_products_query = ret_value(
                self_no_active_test.call("_search", &[leaf], &Object::new()).await?,
                "product.product._search",
            )?;
            queries.push(supplier_products_query);
        }
        // Python: `query = SQL("""(%s)""", SQL("UNION ALL").join(
        //     [SQL("(%s)", query.select()) for query in queries]))`
        let mut selects: Vec<odoo_tools::sql::SqlArg> = Vec::with_capacity(queries.len());
        for query_value in &queries {
            let query = Query::from_token(query_value)
                .ok_or_else(|| OdooError::internal("_search did not return a query token"))?;
            let select = query.select(&[])?;
            selects.push(odoo_tools::sql::SqlArg::Sql(odoo_tools::sql::SQL::format(
                "(%s)",
                [odoo_tools::sql::SqlArg::Sql(select)],
            )?));
        }
        let union = odoo_tools::sql::SQL::new("UNION ALL")?.join(selects)?;
        let query = odoo_tools::sql::SQL::format("(%s)", [odoo_tools::sql::SqlArg::Sql(union)])?;
        // Python: `return [('id', 'in', query)]`
        Ok(Ret::Value(v!([v!(["id", "in", sql_token::to_token(query)])])))
    }
}

method! {
    /// `name_search(self, name='', domain=None, operator='ilike', limit=100)`
    /// (product_product.py:1160), `@api.model`.
    pub async fn name_search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let domain: Option<Value> = p.opt("domain")?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        let limit: Option<i64> = p.opt("limit")?;
        p.done()?;
        let limit = limit.unwrap_or(100);
        // Python: the `(id, display_name)` pairs of the result
        async fn pairs(products: &Records) -> OdooResult<Vec<Value>> {
            let mut rows = Vec::with_capacity(products.len());
            for product in products.sudo(true).iter() {
                rows.push(Value::from_vec([product.get("id").await?, product.get("display_name").await?]));
            }
            Ok(rows)
        }
        if name.is_empty() {
            let domain = domain_or_true(domain.as_ref())?;
            // Python: `favorite_products = self.search_fetch(
            //     domain & Domain("is_favorite", "=", True), ["display_name"], limit=limit)`
            let favorite_products = recs
                .search_fetch(
                    &Value::from_vec(domain.clone().and_(Domain::condition("is_favorite", "=", v!(true))).iter_legacy()),
                    Some(&["display_name"]),
                    0,
                    Some(limit),
                    None,
                )
                .await?;
            // Python: `limit_products = limit and limit - len(favorite_products)`
            let limit_products = limit - favorite_products.len() as i64;
            let mut products = favorite_products;
            // Python: `if limit_products is None or limit_products > 0:`
            if limit_products > 0 {
                let rest = recs
                    .search_fetch(
                        &Value::from_vec(domain.clone().and_(Domain::condition("is_favorite", "=", v!(false))).iter_legacy()),
                        Some(&["display_name"]),
                        0,
                        Some(limit_products),
                        None,
                    )
                    .await?;
                products = products.union_one(&rest)?;
            }
            // Python: `return [(product.id, product.display_name) for product in products.sudo()]`
            return Ok(Ret::Value(Value::from_vec(pairs(&products).await?)));
        }
        // search progressively by the most specific attributes
        let positive_operators = ["=", "ilike", "=ilike", "like", "=like"];
        let is_positive = !odoo_orm::domains::operators::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str());
        let domain = domain_or_true(domain.as_ref())?;
        let mut products = recs.browse(());
        if positive_operators.contains(&operator.as_str()) {
            // Python: `code_operator = '=ilike' if operator == 'ilike' else '='`
            let code_operator = if operator == "ilike" { "=ilike" } else { "=" };
            // Python: `products = self.search_fetch(domain & Domain('default_code', code_operator, name),
            //     ['display_name'], limit=limit) or self.search_fetch(
            //     domain & Domain('barcode', '=', name), ['display_name'], limit=limit)`
            let by_code = recs
                .search_fetch(
                    &Value::from_vec(
                        domain.clone().and_(Domain::condition("default_code", code_operator, Value::from(name.clone()))).iter_legacy(),
                    ),
                    Some(&["display_name"]),
                    0,
                    Some(limit),
                    None,
                )
                .await?;
            products = if !by_code.is_empty() {
                by_code
            } else {
                recs
                    .search_fetch(
                        &Value::from_vec(
                            domain.clone().and_(Domain::condition("barcode", "=", Value::from(name.clone()))).iter_legacy(),
                        ),
                        Some(&["display_name"]),
                        0,
                        Some(limit),
                        None,
                    )
                    .await?
            };
        }
        if products.is_empty() {
            if is_positive {
                // Do not merge the 2 next lines into one single search, SQL search performance would be abysmal
                // on a database with thousands of matching products, due to the huge merge+unique needed for the
                // OR operator (and given the fact that the 'name' lookup results come from the ir.translation table
                // Performing a quick memory merge of ids in Python will give much better performance
                // Python: `products = self.search_fetch(domain & Domain('default_code', operator, name),
                //     ['display_name'], limit=limit)`
                products = recs
                    .search_fetch(
                        &Value::from_vec(
                            domain.clone().and_(Domain::condition("default_code", operator.as_str(), Value::from(name.clone()))).iter_legacy(),
                        ),
                        Some(&["display_name"]),
                        0,
                        Some(limit),
                        None,
                    )
                    .await?;
                // Python: `limit_rest = limit and limit - len(products)`
                let limit_rest = limit - products.len() as i64;
                // Python: `if limit_rest is None or limit_rest > 0:`
                if limit_rest > 0 {
                    // Python: `products_query = self._search(domain & Domain('default_code', operator, name), limit=limit)`
                    let products_query = ret_value(
                        recs.call(
                            "_search",
                            &[Value::from_vec(
                                domain.clone().and_(Domain::condition("default_code", operator.as_str(), Value::from(name.clone()))).iter_legacy(),
                            )],
                            &vals! {"limit": limit},
                        )
                        .await?,
                        "product.product._search",
                    )?;
                    // Python: `products |= self.search_fetch(
                    //     domain & Domain('id', 'not in', products_query) & Domain('name', operator, name),
                    //     ['display_name'], limit=limit_rest)`
                    let rest = recs
                        .search_fetch(
                            &Value::from_vec(
                                domain
                                    .clone()
                                    .and_(Domain::leaf(&v!("id"), &v!("not in"), &products_query)?)
                                    .and_(Domain::condition("name", operator.as_str(), Value::from(name.clone())))
                                    .iter_legacy(),
                            ),
                            Some(&["display_name"]),
                            0,
                            Some(limit_rest),
                            None,
                        )
                        .await?;
                    products = products.union_one(&rest)?;
                }
            } else {
                // Python: `domain_neg = Domain('name', operator, name) & (
                //     Domain('default_code', operator, name) | Domain('default_code', '=', False))`
                let domain_neg = Domain::condition("name", operator.as_str(), Value::from(name.clone())).and_(
                    Domain::condition("default_code", operator.as_str(), Value::from(name.clone()))
                        .or_(Domain::condition("default_code", "=", Value::Bool(false))),
                );
                products = recs
                    .search_fetch(
                        &Value::from_vec(domain.clone().and_(domain_neg).iter_legacy()),
                        Some(&["display_name"]),
                        0,
                        Some(limit),
                        None,
                    )
                    .await?;
            }
        }
        if products.is_empty() && positive_operators.contains(&operator.as_str()) {
            // Python: `if not products and operator in positive_operators
            //     and (m := re.search(r'(\[(.*?)\])', name)):`
            if let Some(captures) = bracket_code().captures(&name) {
                let code = captures.get(2).map(|m| m.as_str()).unwrap_or_default();
                // Python: `match_domain = Domain('default_code', '=', m.group(2))`
                products = recs
                    .search_fetch(
                        &Value::from_vec(domain.clone().and_(Domain::condition("default_code", "=", v!(code))).iter_legacy()),
                        Some(&["display_name"]),
                        0,
                        Some(limit),
                        None,
                    )
                    .await?;
            }
        }
        if products.is_empty() {
            if let Some(partner_id) = recs.env().context().get("partner_id").filter(|v| v.is_truthy()) {
                // still no results, partner in context: search on supplier info as last hope to find something
                // Python: `supplier_domain = Domain([('partner_id', '=', partner_id), '|',
                //     ('product_code', operator, name), ('product_name', operator, name)])`
                let supplier_domain = Domain::new(&v!([
                    v!(["partner_id", "=", partner_id.clone()]),
                    v!("|"),
                    v!(["product_code", operator.clone(), Value::from(name.clone())]),
                    v!(["product_name", operator.clone(), Value::from(name.clone())]),
                ]))?;
                // Python: `match_domain = Domain('product_tmpl_id.seller_ids', 'any', supplier_domain)`
                let match_domain = Domain::condition("product_tmpl_id.seller_ids", "any", Value::from_vec(supplier_domain.iter_legacy()));
                products = recs
                    .search_fetch(
                        &Value::from_vec(domain.clone().and_(match_domain).iter_legacy()),
                        Some(&["display_name"]),
                        0,
                        Some(limit),
                        None,
                    )
                    .await?;
            }
        }
        // Python: `return [(product.id, product.display_name) for product in products.sudo()]`
        Ok(Ret::Value(Value::from_vec(pairs(&products).await?)))
    }
}

method! {
    /// `view_header_get(self, view_id, view_type)` (product_product.py:1216),
    /// `@api.model`.
    pub async fn view_header_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        p.get::<Value>("view_id", Value::Null)?;
        p.get::<Value>("view_type", Value::Null)?;
        p.done()?;
        // Python: `if self.env.context.get('categ_id'):`
        if let Some(categ_id) = recs.env().context().get("categ_id").filter(|v| v.is_truthy()) {
            // Python: `_('Products: %(category)s', category=self.env['product.category']
            //     .browse(self.env.context['categ_id']).name)`
            let category = recs
                .model("product.category")
                .browse(db_ids_of_value(categ_id).into_iter().map(Id::Db).collect::<Vec<_>>())
                .get("name")
                .await?
                .to_string();
            return Ok(Ret::Value(v!(format!("Products: {category}"))));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `get_empty_list_help(self, help_message)` (product_product.py:1388),
    /// `@api.model`.
    pub async fn get_empty_list_help(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _help_message: Value = p.get("help_message", Value::Null)?;
        p.done()?;
        // Python: `self = self.with_context(empty_list_help_document_name=_("product"))`
        let derived = recs.with_context(vals! {"empty_list_help_document_name": "product"});
        cx.call_super(&derived, args, kwargs).await
    }
}

method! {
    /// `search_panel_select_range(self, field_name, **kwargs)`
    /// (product_product.py:1468), `@api.model`.
    pub async fn search_panel_select_range(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        let mut result = ret_object(cx.call_super(recs, args, kwargs).await?, "search_panel_select_range super")?;
        // Python: `if field_name == 'categ_id' and self.env.context.get('product_catalog_order_model')
        //     and 'values' in result:`
        let catalog_order_model = recs.env().context().get("product_catalog_order_model").cloned();
        if field_name == "categ_id" && catalog_order_model.map(|v| v.is_truthy()).unwrap_or(false) && result.contains_key("values") {
            if let Some(values) = result.get_mut("values") {
                // Python: `result['values'].sort(key=lambda v: v.get('display_name', ''))`
                if let Some(items) = values.as_array_mut() {
                    items.sort_by_key(|item| item.get("display_name").map(Value::to_string).unwrap_or_default());
                }
            }
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}
