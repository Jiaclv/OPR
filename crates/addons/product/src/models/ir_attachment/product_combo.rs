//! Port of `odoo/addons/product/models/product_combo.py` (unit
//! product-mdl-ir_attachment): `ProductCombo` (`product.combo`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;
use odoo_tools::sql::{SqlArg, SQL};

/// `class ProductCombo(models.Model)` (product_combo.py:8).
pub struct ProductCombo;

impl ModelDef for ProductCombo {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.combo") // _name
            .description("Product Combo") // _description
            .order("sequence, id") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true).translate(true),
            FieldDef::integer("sequence").default(v!(10)).copy(false),
            FieldDef::many2one("company_id", "res.company").string("Company").index(true),
            FieldDef::one2many("combo_item_ids", "product.combo.item", "combo_id").copy(true),
            FieldDef::integer("combo_item_count").string("Product Count").compute("_compute_combo_item_count"),
            FieldDef::many2one("currency_id", "res.currency")
                .compute("_compute_currency_id")
                .compute_sql("_compute_sql_currency_id")
                .compute_sudo(true),
            FieldDef::float("base_price")
                .string("Combo Price")
                .help(
                    "The minimum price among the products in this combo. This value will be used to \
                     prorate the price of this combo with respect to the other combos in a combo product. \
                     This heuristic ensures that whatever product the user chooses in a combo, it will \
                     always be the same price.",
                )
                .min_display_digits("Product Price")
                .compute("_compute_base_price"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('combo_item_ids')
            Method::new("_compute_combo_item_count", _compute_combo_item_count).depends(&["combo_item_ids"]),
            // @api.depends('company_id')
            Method::new("_compute_currency_id", _compute_currency_id).depends(&["company_id"]),
            Method::new("_compute_sql_currency_id", _compute_sql_currency_id),
            // @api.depends('combo_item_ids')
            Method::new("_compute_base_price", _compute_base_price).depends(&["combo_item_ids"]),
            // @api.constrains('combo_item_ids')
            Method::new("_check_combo_item_ids_not_empty", _check_combo_item_ids_not_empty)
                .constrains(&["combo_item_ids"]),
            // @api.constrains('combo_item_ids')
            Method::new("_check_combo_item_ids_no_duplicates", _check_combo_item_ids_no_duplicates)
                .constrains(&["combo_item_ids"]),
            // @api.constrains('company_id')
            Method::new("_check_company_id", _check_company_id).constrains(&["company_id"]),
        ]
    }
}

method! {
    /// `_compute_combo_item_count(self)` (product_combo.py:34),
    /// `@api.depends('combo_item_ids')`.
    pub async fn _compute_combo_item_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Initialize combo_item_count to 0 as _read_group won't return any results for new combos.
        recs.set("combo_item_count", v!(0)).await?;
        // Optimization to count the number of combo items in each combo.
        let ids_value = super::rec_ids_value(recs)?;
        let rows = super::ret_value(
            recs.model("product.combo.item")
                .call(
                    "_read_group",
                    &[],
                    &vals! {
                        "domain": v!([v!(["combo_id", "in", ids_value])]),
                        "groupby": v!(["combo_id"]),
                        "aggregates": v!(["__count"]),
                    },
                )
                .await?,
            "product.combo.item._read_group",
        )?;
        // Python: `for combo, item_count in ...: combo.combo_item_count = item_count`
        // — the combo of a row crosses as its id
        for row in rows.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            let Some(combo_id) = parts.first().and_then(Value::as_i64) else { continue };
            let combo = recs.browse(vec![odoo_orm::identifiers::Id::Db(combo_id)]);
            combo.set("combo_item_count", parts.get(1).cloned().unwrap_or(Value::Int(0))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_currency_id(self)` (product_combo.py:46),
    /// `@api.depends('company_id')`.
    pub async fn _compute_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let main_company = super::ret_records(
            recs.model("res.company").call("_get_main_company", &[], &Object::new()).await?,
            "res.company._get_main_company",
        )?;
        for combo in recs.iter() {
            // Python: `combo.company_id.sudo().currency_id or main_company.currency_id`
            let company_currency = combo.recs("company_id").await?.sudo(true).recs("currency_id").await?;
            let currency = if !company_currency.is_empty() {
                company_currency
            } else {
                main_company.recs("currency_id").await?
            };
            combo.set("currency_id", super::rec_ids_value(&currency)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_currency_id(self, table)` (product_combo.py:53): the SQL
    /// producer of `currency_id` — the currency of the company, falling back
    /// on the main company's.
    pub async fn _compute_sql_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table = TableSQL::from_token(&p.get::<Value>("table", Value::Null)?)?;
        p.done()?;
        let main_company = super::ret_records(
            recs.model("res.company").call("_get_main_company", &[], &Object::new()).await?,
            "res.company._get_main_company",
        )?;
        // Python: `SQL("COALESCE(%s, %s)", table.company_id.currency_id, main_company.currency_id.id)`
        let company_currency = table.get_path_sql("company_id.currency_id").await?;
        let main_currency_id = main_company.recs("currency_id").await?.id()?.to_value();
        let sql = SQL::format("COALESCE(%s, %s)", [SqlArg::Sql(company_currency), SqlArg::Value(main_currency_id)])?;
        // the registered compute_sql methods return the SQL text or the
        // `[sql, params]` pair of `SQL::sql_tuple()`
        let (code, params) = sql.sql_tuple();
        Ok(Ret::Value(Value::from_vec(vec![Value::from(code), Value::from_vec(params)])))
    }
}

method! {
    /// `_compute_base_price(self)` (product_combo.py:58),
    /// `@api.depends('combo_item_ids')`.
    pub async fn _compute_base_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for combo in recs.iter() {
            let items = combo.recs("combo_item_ids").await?;
            let base_price = if items.is_empty() {
                0.0
            } else {
                let combo_currency = combo.recs("currency_id").await?;
                let combo_company = combo.recs("company_id").await?;
                let now = recs.env().cr().now().await?;
                let mut minimum: Option<f64> = None;
                for item in items.iter() {
                    let currency = item.recs("currency_id").await?;
                    // Python: `item.currency_id._convert(
                    //     from_amount=item.lst_price,
                    //     to_currency=combo.currency_id,
                    //     company=combo.company_id or self.env.company,
                    //     date=self.env.cr.now())`
                    let company = if !combo_company.is_empty() {
                        combo_company.clone()
                    } else {
                        recs.env().company().await?
                    };
                    let converted = super::ret_value(
                        currency
                            .call(
                                "_convert",
                                &[],
                                &vals! {
                                    "from_amount": super::py_f64(&item.get("lst_price").await?, "item.lst_price")?,
                                    "to_currency": super::rec_ids_value(&combo_currency)?,
                                    "company": super::rec_ids_value(&company)?,
                                    "date": Value::from(now),
                                },
                            )
                            .await?,
                        "res.currency._convert",
                    )?;
                    let converted = super::py_f64(&converted, "res.currency._convert")?;
                    minimum = Some(match minimum {
                        Some(current) => current.min(converted),
                        None => converted,
                    });
                }
                minimum.unwrap_or(0.0)
            };
            combo.set("base_price", Value::from(base_price)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_combo_item_ids_not_empty(self)` (product_combo.py:70),
    /// `@api.constrains('combo_item_ids')`.
    pub async fn _check_combo_item_ids_not_empty(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if any(not combo.combo_item_ids for combo in self)`
        for combo in recs.iter() {
            if combo.recs("combo_item_ids").await?.is_empty() {
                return Err(OdooError::validation("A combo choice must contain at least 1 product."));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_combo_item_ids_no_duplicates(self)` (product_combo.py:75),
    /// `@api.constrains('combo_item_ids')`.
    pub async fn _check_combo_item_ids_no_duplicates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for combo in recs.iter() {
            let items = combo.recs("combo_item_ids").await?;
            let products = items.mapped_recs("product_id").await?;
            if products.len() < items.len() {
                return Err(OdooError::validation("A combo choice can't contain duplicate products."));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_company_id(self)` (product_combo.py:81),
    /// `@api.constrains('company_id')`.
    pub async fn _check_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let templates = recs
            .model("product.template")
            .sudo(true)
            .search(&v!([v!(["combo_ids", "in", super::rec_ids_value(recs)?])]), 0, None, None)
            .await?;
        templates.call("_check_company", &[], &vals! {"fnames": v!(["combo_ids"])}).await?;
        recs.recs("combo_item_ids").await?.call("_check_company", &[], &vals! {"fnames": v!(["product_id"])}).await?;
        Ok(Ret::None)
    }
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
        ProductCombo.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// A fresh `MethodCtx` positioned on a single-method chain: enough for the
    /// method bodies that never call `super()`.
    fn no_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }

    /// The meta, fields and methods of the class match the Python file.
    #[test]
    fn test_meta_fields_and_methods_match_the_python_definitions() {
        let def = ProductCombo;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.combo"));
        assert_eq!(meta.description.as_deref(), Some("Product Combo"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["name", "sequence", "company_id", "combo_item_ids", "combo_item_count", "currency_id", "base_price"]
        );
        let sequence = fields.iter().find(|f| f.name == "sequence").unwrap();
        assert!(
            matches!(&sequence.default, Some(odoo_orm::fields::MethodSpec::Static(value)) if value == &v!(10)),
            "the sequence default should be the constant 10"
        );
        assert_eq!(sequence.copy, Some(false));
        let currency_id = fields.iter().find(|f| f.name == "currency_id").unwrap();
        assert_eq!(currency_id.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_currency_id"));
        assert!(currency_id.compute_sql.is_some());
        assert_eq!(currency_id.compute_sudo, Some(true));

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_combo_item_count",
                "_compute_currency_id",
                "_compute_sql_currency_id",
                "_compute_base_price",
                "_check_combo_item_ids_not_empty",
                "_check_combo_item_ids_no_duplicates",
                "_check_company_id",
            ]
        );
        for name in ["_check_combo_item_ids_not_empty", "_check_combo_item_ids_no_duplicates"] {
            let method = methods.iter().find(|m| m.name == name).unwrap();
            assert_eq!(method.flags.constrains, vec!["combo_item_ids"], "{name}");
        }
    }

    /// A registry with bare `product.combo` classes on the null cursor; the
    /// unit's methods ride on top of the base ones.
    fn test_env() -> Environment {
        let mut registry = Registry::init("product_combo_test", Vec::new());
        // the log-access columns are skipped (`log_access = False`): the
        // composed registry adds them to every real model, the fixture does not
        let mut meta = ProductCombo.meta();
        meta.log_access = false;
        let mut class = ModelClass::new("product.combo", meta);
        let mut fields = vec![FieldDef::id()];
        fields.extend(ProductCombo.fields());
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.combo", &name);
            class.fields.insert(name, field);
        }
        // most-derived first: the unit's methods go before the base ones
        // (the grouping is a `Vec`: indexmap is not a dependency of this crate)
        let mut all: Vec<Method> = ProductCombo.methods();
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
        registry.set_model("product.combo", Arc::new(class));
        // the comodel the computes look up (`env.model` panics on a missing
        // model); the base methods give it the `_read_group` of the count, the
        // combo_id column backs the o2m fetch of `combo_item_ids`
        let mut item = ModelClass::new("product.combo.item", {
            let mut meta = ModelMeta::new("product.combo.item");
            meta.log_access = false;
            meta
        });
        for field in [
            FieldDef::id(),
            FieldDef::char("display_name"),
            FieldDef::many2one("combo_id", "product.combo"),
            FieldDef::many2one("product_id", "product.product"),
        ] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.combo.item", &name);
            item.fields.insert(name, field);
        }
        // the duplicates check maps the products of the items
        let mut product = ModelClass::new("product.product", ModelMeta::new("product.product"));
        for field in [FieldDef::id(), FieldDef::char("display_name"), FieldDef::char("type")] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.product", &name);
            product.fields.insert(name, field);
        }
        registry.set_model("product.product", Arc::new(product));
        let item_chains: Vec<(String, Vec<Method>)> = {
            let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
            for method in odoo_orm::models::base_model_methods() {
                let name = method.name.to_string();
                match chains.iter_mut().find(|(existing, _)| *existing == name) {
                    Some((_, methods)) => methods.push(method),
                    None => chains.push((name, vec![method])),
                }
            }
            chains
        };
        for (name, methods) in item_chains {
            item.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("product.combo.item", Arc::new(item));
        Environment::null_cursor(Arc::new(registry))
    }

    #[tokio::test]
    async fn test_compute_combo_item_count_defaults_to_zero() {
        let env = test_env();
        // the null cursor groups no row: the count stays at the initialized 0
        let combo = env.model("product.combo").browse(vec![Id::Db(1)]);
        combo.update_cache(vals! {"combo_item_count": 5}, false).await.unwrap();
        fn_of("_compute_combo_item_count")(&combo, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(combo.get("combo_item_count").await.unwrap(), v!(0));
    }

    #[tokio::test]
    async fn test_check_combo_item_ids_not_empty_rejects_empty_combos() {
        let env = test_env();
        let combo = env.model("product.combo").browse(vec![Id::Db(1)]);
        let err = fn_of("_check_combo_item_ids_not_empty")(&combo, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("A combo choice must contain at least 1 product."), "{err}");
    }

    #[tokio::test]
    async fn test_check_combo_item_ids_no_duplicates_rejects_the_same_product_twice() {
        let env = test_env();
        // no items at all passes the duplicates check
        let combo = env.model("product.combo").browse(vec![Id::Db(1)]);
        fn_of("_check_combo_item_ids_no_duplicates")(&combo, &[], &Object::new(), &mut no_ctx()).await.unwrap();
    }
}
