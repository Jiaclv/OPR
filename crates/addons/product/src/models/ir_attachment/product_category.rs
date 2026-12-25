//! Port of `odoo/addons/product/models/product_category.py` (unit
//! product-mdl-ir_attachment): `ProductCategory` (`product.category`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::query::{Query, TableSQL};
use odoo_tools::sql::{SqlArg, SQL};

/// `class ProductCategory(models.Model)` (product_category.py:10).
pub struct ProductCategory;

impl ModelDef for ProductCategory {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'product.category'`, `_inherit = ['mail.thread']`
        let mut meta = ModelMeta::new("product.category");
        meta.inherit = vec!["mail.thread".to_string()];
        meta.description("Product Category") // _description
            .parent_store() // _parent_store = True (_parent_name defaults to parent_id)
            .rec_name("complete_name") // _rec_name
            // Make sure the deeper categories are last, so that pricelist rules
            // targeting deeper rules take precedence over more global one
            // (thanks to the descending order) on categ_id field. It's more
            // efficient than using the complete_name which is quite complex,
            // even with the compute_sql support.
            .order("parent_path")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").index(IndexSpec::Trigram).required(true).translate(true),
            FieldDef::char("complete_name")
                .string("Complete Name")
                .compute("_compute_complete_name")
                .search("_search_complete_name")
                .compute_sql("_compute_sql_complete_name")
                .recursive(true)
                .compute_sudo(true),
            FieldDef::many2one("parent_id", "product.category").string("Parent Category").index(true).ondelete("cascade"),
            FieldDef::char("parent_path").index(true),
            FieldDef::one2many("child_id", "product.category", "parent_id").string("Child Categories"),
            FieldDef::integer("product_count")
                .string("# Products")
                .compute("_compute_product_count")
                .help("The number of products under this category (Does not consider the children categories)"),
            FieldDef::properties_definition("product_properties_definition").string("Product Properties"),
            FieldDef::many2one("company_id", "res.company").tracking(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === COMPUTE METHODS ===
            // @api.depends('name', 'parent_id.complete_name')
            // @api.depends_context('lang')
            Method::new("_compute_complete_name", _compute_complete_name)
                .depends(&["name", "parent_id.complete_name"])
                .depends_context(&["lang"]),
            Method::new("_compute_sql_complete_name", _compute_sql_complete_name),
            Method::new("_search_complete_name", _search_complete_name),
            Method::new("_compute_product_count", _compute_product_count),
            // @api.depends_context('hierarchical_naming')
            Method::new("_compute_display_name", _compute_display_name).depends_context(&["hierarchical_naming"]),
            // === CONSTRAINT METHODS ===
            // @api.constrains('company_id')
            Method::new("_check_company_id", _check_company_id).constrains(&["company_id"]),
            // === CRUD METHODS ===
            // @api.model
            Method::new("name_create", name_create).model(),
        ]
    }
}

method! {
    /// `_compute_complete_name(self)` (product_category.py:44),
    /// `@api.depends('name', 'parent_id.complete_name')`,
    /// `@api.depends_context('lang')`.
    pub async fn _compute_complete_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for category in recs.iter() {
            let parent = category.recs("parent_id").await?;
            if !parent.is_empty() {
                // Python: `'%s / %s' % (category.parent_id.complete_name, category.name)`
                let parent_complete_name = parent.get("complete_name").await?.to_string();
                let name = category.get("name").await?.to_string();
                category.set("complete_name", format!("{parent_complete_name} / {name}")).await?;
            } else {
                let name = category.get("name").await?;
                category.set("complete_name", name).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_complete_name(self, table)` (product_category.py:51): the
    /// SQL producer of `complete_name` — the aggregated names of the
    /// ancestors of the path.
    pub async fn _compute_sql_complete_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table = TableSQL::from_token(&p.get::<Value>("table", Value::Null)?)?;
        p.done()?;
        // Python: `model = table._model`
        //         `alias = Query.make_alias(self._table, 'ancestor')`
        //         `ancestor = Query(model, alias).table`
        let model = table
            .model()
            .cloned()
            .ok_or_else(|| OdooError::internal("cannot compute the SQL of complete_name without a model"))?;
        let alias = Query::make_alias(&recs.class().table(), "ancestor");
        let ancestor = Query::new(Some(&model), Some(&alias), None)?.table();
        let sql = sql_format_named(
            "(
                SELECT string_agg(%(ancestor_name)s, ' / ' ORDER BY path.ord)
                  FROM unnest(string_to_array(rtrim(%(parent_path)s, '/'), '/'))
                       WITH ORDINALITY AS path(ancestor_id, ord)
                  JOIN %(ancestor_table)s AS %(ancestor_alias)s
                    ON %(ancestor_id)s = path.ancestor_id::int
            )",
            &[
                ("ancestor_name", SqlArg::Sql(ancestor.get("name")?)),
                ("parent_path", SqlArg::Sql(table.get("parent_path")?)),
                ("ancestor_table", SqlArg::Sql(SQL::identifier(&recs.class().table())?)),
                ("ancestor_alias", SqlArg::Sql(SQL::identifier(&alias)?)),
                ("ancestor_id", SqlArg::Sql(ancestor.id()?)),
            ],
        )?;
        // the registered compute_sql methods return the SQL text or the
        // `[sql, params]` pair of `SQL::sql_tuple()`
        let (code, params) = sql.sql_tuple();
        Ok(Ret::Value(Value::from_vec(vec![Value::from(code), Value::from_vec(params)])))
    }
}

method! {
    /// `_search_complete_name(self, operator, value)` (product_category.py:70):
    /// the `search` method of `complete_name`.
    pub async fn _search_complete_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if odoo_orm::domains::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            // Python: `return NotImplemented` — the domain machinery retries
            // with the inverse operator on the NotImplementedError
            return Err(OdooError::internal("NotImplementedError"));
        }
        if recs.env().context().get("import_file").map(Value::is_truthy).unwrap_or(false) {
            // Python: `complete_name = next(iter(value))`
            let complete_name = value
                .as_slice()
                .and_then(<[Value]>::first)
                .cloned()
                .ok_or_else(|| OdooError::internal("StopIteration: _search_complete_name got an empty value"))?;
            let name = complete_name.to_string().rsplit(" / ").next().unwrap_or_default().to_string();
            let candidates = recs.search(&v!([v!(["name", "=", name])]), 0, None, None).await?;
            let candidates = candidates
                .filtered(|candidate| {
                    let complete_name = complete_name.clone();
                    Box::pin(async move { Ok(candidate.get("complete_name").await?.py_eq(&complete_name)) })
                })
                .await?;
            let ids = Value::from_vec(candidates.ids().iter().map(Id::to_value));
            return Ok(Ret::Value(v!([v!(["id", "in", ids])])));
        }
        let candidates = recs.search(&v!([v!(["name", operator.clone(), value.clone()])]), 0, None, None).await?;
        let ids = Value::from_vec(candidates.ids().iter().map(Id::to_value));
        Ok(Ret::Value(v!([
            v!("|"),
            v!(["name", operator, value]),
            v!(["id", "child_of", ids]),
        ])))
    }
}

method! {
    /// `_compute_product_count(self)` (product_category.py:83).
    pub async fn _compute_product_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // read_group_res = self.env['product.template']._read_group(
        //     [('categ_id', 'child_of', self.ids)], ['categ_id'], ['__count'])
        let ids_value = super::rec_ids_value(recs)?;
        let rows = super::ret_value(
            recs.model("product.template")
                .call(
                    "_read_group",
                    &[],
                    &vals! {
                        "domain": v!([v!(["categ_id", "child_of", ids_value.clone()])]),
                        "groupby": v!(["categ_id"]),
                        "aggregates": v!(["__count"]),
                    },
                )
                .await?,
            "product.template._read_group",
        )?;
        // group_data = {categ.id: count for categ, count in read_group_res}
        let mut group_data = std::collections::HashMap::new();
        for row in rows.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            if let (Some(categ), Some(count)) = (parts.first().and_then(Value::as_i64), parts.get(1).and_then(Value::to_i64))
            {
                group_data.insert(categ, count);
            }
        }
        for categ in recs.iter() {
            let mut product_count = 0;
            // Python: `for sub_categ_id in categ.search([('id', 'child_of', categ.ids)]).ids`
            let sub_categories = categ
                .search(&v!([v!(["id", "child_of", super::rec_ids_value(&categ)?])]), 0, None, None)
                .await?;
            for sub_categ_id in sub_categories.ids() {
                if let Some(id) = sub_categ_id.as_i64() {
                    product_count += group_data.get(&id).copied().unwrap_or(0);
                }
            }
            categ.set("product_count", Value::Int(product_count)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (product_category.py:93),
    /// `@api.depends_context('hierarchical_naming')`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.env.context.get('hierarchical_naming', True)`
        let hierarchical_naming = recs
            .env()
            .context()
            .get("hierarchical_naming")
            .map(Value::is_truthy)
            .unwrap_or(true);
        if hierarchical_naming {
            return cx.call_super(recs, args, kwargs).await;
        }
        for record in recs.iter() {
            let name = record.get("name").await?;
            record.set("display_name", name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_company_id(self)` (product_category.py:102),
    /// `@api.constrains('company_id')`.
    pub async fn _check_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for (_key, (company, categories)) in recs.grouped_field("company_id").await? {
            if !company.is_truthy() {
                // Shared categories can be set on any product
                continue;
            }
            let category_ids = Value::from_vec(categories.ids().iter().map(Id::to_value));
            let invalid_products = recs
                .model("product.template")
                .sudo(true)
                .search(&v!([v!(["company_id", "!=", company.clone()]), v!(["categ_id", "in", category_ids])]), 0, None, None)
                .await?;
            if !invalid_products.is_empty() {
                if categories.len() > 1 {
                    let names = categories.mapped("display_name").await?;
                    let names = names.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
                    return Err(OdooError::validation(format!(
                        "You cannot change the company of {names} as they hold products \
                         shared between companies or belonging to other companies."
                    )));
                }
                let name = categories.get("display_name").await?.to_string();
                return Err(OdooError::validation(format!(
                    "You cannot change the company of {name} as it holds products \
                     shared between companies or belonging to other companies."
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `name_create(self, name)` (product_category.py:128), `@api.model`.
    pub async fn name_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        let category = super::ret_records(
            recs.call("create", &[Value::Object(vals! {"name": name})], &Object::new()).await?,
            "create",
        )?;
        let id = category.id()?.to_value();
        let display_name = category.get("display_name").await?;
        Ok(Ret::Value(Value::Tuple(vec![id, display_name])))
    }
}

/// `SQL(code, **kwargs)` with SQL-valued named arguments: the local form of
/// `LiteralSQL.__init__` for that shape — `named_to_positional_printf` orders
/// the placeholders and the SQL terms are spliced positionally (the port's
/// `SQL::format_named` only accepts plain parameters).
fn sql_format_named(code: &str, named: &[(&str, SqlArg)]) -> OdooResult<SQL> {
    let mut converted = String::with_capacity(code.len());
    let mut rest = code;
    let mut ordered: Vec<SqlArg> = Vec::with_capacity(named.len());
    while let Some(start) = rest.find("%(") {
        converted.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find(")s").ok_or_else(|| {
            OdooError::internal(format!("named_to_positional_printf: unterminated placeholder in {code:?}"))
        })?;
        let name = &after[..end];
        let arg = named
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, arg)| arg.clone())
            .ok_or_else(|| OdooError::internal(format!("named_to_positional_printf: missing argument {name:?}")))?;
        ordered.push(arg);
        converted.push_str("%s");
        rest = &after[end + 2..];
    }
    converted.push_str(rest);
    SQL::format(converted, ordered)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::MethodFn;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of the model.
    fn fn_of(name: &str) -> MethodFn {
        ProductCategory.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// A fresh `MethodCtx` positioned on a single-method chain: enough for the
    /// method bodies that never call `super()`.
    fn no_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }

    /// The meta, fields and methods of the class match the Python file.
    #[test]
    fn test_meta_fields_and_methods_match_the_python_definitions() {
        let def = ProductCategory;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.category"));
        assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
        assert_eq!(meta.description.as_deref(), Some("Product Category"));
        assert!(meta.parent_store);
        assert_eq!(meta.rec_name.as_deref(), Some("complete_name"));
        assert_eq!(meta.order.as_deref(), Some("parent_path"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "complete_name",
                "parent_id",
                "parent_path",
                "child_id",
                "product_count",
                "product_properties_definition",
                "company_id",
            ]
        );
        let name = fields.iter().find(|f| f.name == "name").unwrap();
        assert_eq!(name.index, Some(IndexSpec::Trigram));
        let complete_name = fields.iter().find(|f| f.name == "complete_name").unwrap();
        assert_eq!(complete_name.search.as_ref().and_then(|s| s.as_name()), Some("_search_complete_name"));
        assert!(complete_name.compute_sql.is_some());
        assert_eq!(complete_name.recursive, Some(true));
        assert_eq!(complete_name.compute_sudo, Some(true));
        let company_id = fields.iter().find(|f| f.name == "company_id").unwrap();
        assert!(company_id.tracking.is_some());

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_complete_name",
                "_compute_sql_complete_name",
                "_search_complete_name",
                "_compute_product_count",
                "_compute_display_name",
                "_check_company_id",
                "name_create",
            ]
        );
        let check = methods.iter().find(|m| m.name == "_check_company_id").unwrap();
        assert_eq!(check.flags.constrains, vec!["company_id"]);
        let create = methods.iter().find(|m| m.name == "name_create").unwrap();
        assert!(create.flags.model);
    }

    /// The `sql_format_named` helper splices the SQL terms in the order the
    /// placeholders appear, keeping the plain values as parameters.
    #[test]
    fn test_sql_format_named_orders_the_placeholders() {
        let sql = sql_format_named(
            "%(b)s and %(a)s and %(b)s",
            &[
                ("a", SqlArg::Sql(SQL::new("A").unwrap())),
                ("b", SqlArg::Value(Value::from("bee"))),
            ],
        )
        .unwrap();
        let (code, params) = sql.sql_tuple();
        // the SQL term is spliced into the code, the plain values stay
        // parameters (Python: `SQL("%(b)s and %(a)s and %(b)s", ...)`)
        assert_eq!(code, "%s and A and %s");
        assert_eq!(params, vec![Value::from("bee"), Value::from("bee")]);
    }

    /// A registry with a bare `product.category` (name, complete_name,
    /// parent_id) on the null cursor; the unit's methods ride on top of the
    /// base ones. The log-access columns are skipped (`log_access = False`):
    /// the composed registry adds them to every real model, the fixture does
    /// not.
    fn test_env() -> Environment {
        let mut registry = Registry::init("product_category_test", Vec::new());
        let mut meta = ProductCategory.meta();
        meta.log_access = false;
        let mut class = ModelClass::new("product.category", meta);
        let mut fields = vec![FieldDef::id(), FieldDef::char("display_name")];
        for field in ProductCategory.fields() {
            if field.name == "complete_name" {
                // the compute_sql producer needs a registered model on the
                // table; the fixture drops the SQL producer like the other
                // compute fields
                let mut field = field;
                field.compute_sql = None;
                fields.push(field);
                continue;
            }
            fields.push(field);
        }
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.category", &name);
            class.fields.insert(name, field);
        }
        // most-derived first: the unit's methods go before the base ones
        // (the grouping is a `Vec`: indexmap is not a dependency of this crate)
        let mut all: Vec<Method> = ProductCategory.methods();
        all.extend(odoo_orm::models::base_model_methods());
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in all {
            let name = method.name.to_string();
            match chains.iter_mut().find(|(existing, _)| *existing == name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((name, vec![method])),
            }
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("product.category", Arc::new(class));
        // the comodels the methods look up (`env.model` panics on a missing
        // model): the constraint browses their (empty) recordsets
        for model in ["res.company", "product.template"] {
            let mut class = ModelClass::new(model, ModelMeta::new(model));
            class.fields.insert("id".to_string(), FieldDef::id());
            class.fields.insert("display_name".to_string(), FieldDef::char("display_name"));
            registry.set_model(model, Arc::new(class));
        }
        Environment::null_cursor(Arc::new(registry))
    }

    /// A category record with cached values.
    async fn category(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("product.category").browse(vec![Id::Db(id)]);
        recs.update_cache(values, false).await.unwrap();
        recs
    }

    #[tokio::test]
    async fn test_compute_complete_name_with_and_without_parent() {
        let env = test_env();
        // a category without a parent (parent_id false in the cache): the
        // complete_name is the name
        let child = category(&env, 2, vals! {"name": "Saleable", "parent_id": false}).await;
        fn_of("_compute_complete_name")(&child, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(child.get("complete_name").await.unwrap(), v!("Saleable"));
    }

    #[tokio::test]
    async fn test_compute_complete_name_joins_the_parent_chain() {
        let env = test_env();
        // parent 1 in the cache of the child env: the joined complete name
        let parent = category(&env, 1, vals! {"name": "All", "complete_name": "All"}).await;
        let child = env.model("product.category").browse(vec![Id::Db(2)]);
        child.update_cache(vals! {"name": "Saleable", "parent_id": 1}, false).await.unwrap();
        let _ = parent;
        fn_of("_compute_complete_name")(&child, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(child.get("complete_name").await.unwrap(), v!("All / Saleable"));
    }

    /// The method chain `[override, base compute]` used by the display-name
    /// tests (the override delegates to the base on the default branch).
    fn display_name_chain() -> MethodCtx {
        let mut methods = vec![Method::new("_compute_display_name", fn_of("_compute_display_name"))];
        methods.extend(odoo_orm::models_display_name::base_methods());
        MethodCtx::new(Arc::new(MethodChain::from_methods(methods)), 0)
    }

    #[tokio::test]
    async fn test_compute_display_name_hierarchical_naming() {
        let env = test_env();
        // hierarchical_naming defaults to True: the base compute runs (it uses
        // the rec_name `complete_name`). Python reads the flag from the
        // environment context.
        let recs = category(&env, 1, vals! {"complete_name": "All / Saleable"}).await;
        let mut cx = display_name_chain();
        fn_of("_compute_display_name")(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert_eq!(recs.get("display_name").await.unwrap(), v!("All / Saleable"));
        // hierarchical_naming=False: the plain name
        let recs = category(&env, 2, vals! {"name": "All"}).await;
        let recs = recs.with_context(vals! {"hierarchical_naming": false});
        let mut cx = display_name_chain();
        fn_of("_compute_display_name")(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert_eq!(recs.get("display_name").await.unwrap(), v!("All"));
    }

    #[tokio::test]
    async fn test_search_complete_name_rejects_negative_operators() {
        let env = test_env();
        let recs = env.model("product.category");
        let err = fn_of("_search_complete_name")(
            &recs,
            &[v!("not like"), v!("All")],
            &Object::new(),
            &mut no_ctx(),
        )
        .await
        .unwrap_err();
        // Python returns NotImplemented and the domain machinery retries with
        // the inverse operator; the port raises the same internal error
        assert_eq!(format!("{err}"), "NotImplementedError");
    }

    #[tokio::test]
    async fn test_search_complete_name_domain() {
        let env = test_env();
        let recs = env.model("product.category");
        let domain = super::super::ret_value(
            fn_of("_search_complete_name")(&recs, &[v!("like"), v!("All")], &Object::new(), &mut no_ctx())
                .await
                .unwrap(),
            "_search_complete_name",
        )
        .unwrap();
        // the null cursor finds no candidate: the child_of leaf carries []
        assert_eq!(
            domain,
            v!(["|", v!(["name", "like", "All"]), v!(["id", "child_of", v!([])])])
        );
    }

    #[tokio::test]
    async fn test_search_complete_name_import_file_branch() {
        let env = test_env();
        // Python reads `import_file` from the environment context
        let recs = env.model("product.category").with_context(vals! {"import_file": true});
        let domain = super::super::ret_value(
            fn_of("_search_complete_name")(&recs, &[v!("="), v!(["All / Saleable"])], &Object::new(), &mut no_ctx())
                .await
                .unwrap(),
            "_search_complete_name",
        )
        .unwrap();
        // the candidates searched by the last path segment: none on the null
        // cursor, the id/in leaf is empty
        assert_eq!(domain, v!([v!(["id", "in", v!([])])]));
    }

    #[tokio::test]
    async fn test_check_company_id_allows_shared_categories() {
        let env = test_env();
        let recs = category(&env, 1, vals! {"company_id": false}).await;
        fn_of("_check_company_id")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
    }
}
